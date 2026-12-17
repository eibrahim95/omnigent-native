use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Font, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Task,
    TestSupportExt as _, TextRun, Window, div, prelude::FluentBuilder as _, px, relative,
};
use rust_i18n::t;

use super::keychain::SharedKeychain;
use super::model::{SignInProblem, SignInRequest, SignedIn, sign_in};
use crate::{compatibility, connect, db::Db, l10n, server::ServerUrl, shared};

pub enum SignInEvent {
    SignedIn(Box<SignedIn>),
    /// Back to Connect, where the official app's Server > Change Server… leads.
    ChangeServer(ServerUrl),
}

/// The username and password form of an accounts-mode server, after the
/// official web UI's sign-in page (`LoginPage.tsx`). The password stays in
/// the field and the request; nothing writes it anywhere.
pub struct SignInPage {
    db: Db,
    keychain: SharedKeychain,
    request: SignInRequest,
    username: Entity<InputState>,
    password: Entity<InputState>,
    signing_in: bool,
    problem: Option<SignInProblem>,
    /// Set when the page goes, so a sign-in still running writes nothing.
    cancelled: Arc<AtomicBool>,
    _attempt: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SignInEvent> for SignInPage {}

impl Drop for SignInPage {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

impl SignInPage {
    pub fn new(
        db: Db,
        keychain: SharedKeychain,
        request: SignInRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let remembered = request.username.clone().unwrap_or_default();
        let username = cx.new(|cx| InputState::new(window, cx).default_value(remembered.clone()));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let first = if remembered.is_empty() {
            &username
        } else {
            &password
        };
        first.update(cx, |input, cx| input.focus(window, cx));
        let submit_on_enter = |this: &mut Self,
                               _: &Entity<InputState>,
                               event: &InputEvent,
                               window: &mut Window,
                               cx: &mut Context<Self>| {
            match event {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&username, window, submit_on_enter),
            cx.subscribe_in(&password, window, submit_on_enter),
        ];
        Self {
            db,
            keychain,
            request,
            username,
            password,
            signing_in: false,
            problem: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            _attempt: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn server(&self) -> &ServerUrl {
        &self.request.url
    }

    pub fn is_signing_in(&self) -> bool {
        self.signing_in
    }

    pub fn problem(&self) -> Option<&SignInProblem> {
        self.problem.as_ref()
    }

    fn can_submit(&self, cx: &App) -> bool {
        !self.signing_in && !self.password.read(cx).value().is_empty()
    }

    /// Signs in, as the official form does on submit: both fields are
    /// required, and a second submit while one runs does nothing.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.signing_in {
            return;
        }
        let username = self.username.read(cx).value().trim().to_owned();
        let password = self.password.read(cx).value().to_string();
        if username.is_empty() {
            self.username
                .update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if password.is_empty() {
            self.password
                .update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        self.signing_in = true;
        self.problem = None;
        cx.notify();
        let db = self.db.clone();
        let keychain = self.keychain.clone();
        let url = self.request.url.clone();
        let cancelled = self.cancelled.clone();
        let server_name = self.request.server_name.clone();
        let attempt = cx.background_spawn(async move {
            sign_in(&db, keychain, url, &username, &password, &cancelled).map(|signed_in| {
                signed_in.map(|signed_in| connect::name_signed_in(&db, signed_in, server_name))
            })
        });
        self._attempt = Some(cx.spawn_in(window, async move |this, cx| {
            let result = attempt.await;
            this.update_in(cx, |this, window, cx| {
                this.signing_in = false;
                match result {
                    Ok(None) => {}
                    Ok(Some(signed_in)) => {
                        if let Some(error) = &signed_in.not_saved {
                            window.push_notification(
                                shared(t!("sign_in.not_saved", error = error)),
                                cx,
                            );
                        }
                        cx.emit(SignInEvent::SignedIn(Box::new(signed_in)));
                    }
                    Err(problem) => {
                        this.problem = Some(problem);
                        this.password
                            .update(cx, |input, cx| input.focus(window, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn render_alert(
        &self,
        id: &'static str,
        message: SharedString,
        detail: Option<SharedString>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let danger = cx.theme().danger;
        div()
            .id(id)
            .role(Role::Alert)
            .test_support()
            .aria_label(message.clone())
            .rounded(px(ALERT_RADIUS))
            .border_1()
            .border_color(danger.opacity(0.4))
            .bg(danger.opacity(0.1))
            .px_3()
            .py_2()
            .text_start(cx)
            .text_color(danger)
            .child(lines(&message, danger, None, false, window, cx))
            .children(detail.map(|detail| {
                Label::new(detail)
                    .line_height(px(TEXT_UI_LINE_HEIGHT))
                    .text_color(danger)
            }))
    }

    fn render_field(
        &self,
        id: &'static str,
        label: SharedString,
        input: &Entity<InputState>,
        cx: &App,
    ) -> impl IntoElement {
        v_flex()
            .gap(px(FIELD_GAP))
            .child(
                div()
                    .text_start(cx)
                    .font_weight(FontWeight::MEDIUM)
                    .pt(px(LABEL_GLYPH_DROP))
                    .mb(px(-LABEL_GLYPH_DROP))
                    .child(Label::new(label.clone()).line_height(px(LABEL_LINE_HEIGHT))),
            )
            .child(
                Input::new(input)
                    .id(id)
                    .aria_label(label)
                    .disabled(self.signing_in)
                    .h(px(CONTROL_HEIGHT))
                    .px(px(INPUT_PADDING_X))
                    .bg(cx.theme().background)
                    .when(self.signing_in, |field| {
                        let fill = if cx.theme().is_dark() {
                            DISABLED_INPUT_FILL_DARK
                        } else {
                            DISABLED_INPUT_FILL
                        };
                        let input = cx.theme().input;
                        let filled = cx.theme().background.blend(input.opacity(fill));
                        field
                            .bg(faded(filled, DISABLED_OPACITY, cx))
                            .border_color(faded(filled.blend(input), DISABLED_OPACITY, cx))
                    }),
            )
    }
}

/// `color` at `opacity` over the page, as CSS `opacity` composites a whole
/// control; GPUI fades each layer on its own instead.
fn faded(color: Hsla, opacity: f32, cx: &App) -> Hsla {
    cx.theme().background.blend(color.opacity(opacity))
}

/// The notice shown in the app once signed in when the keychain did not
/// take the refresh grant (the Servers page's "Keychain unavailable" state).
pub fn keychain_warning(window: &Window, cx: &App) -> impl IntoElement {
    let danger = cx.theme().danger;
    let message = shared(t!("sign_in.keychain_not_kept"));
    div()
        .id("keychain-warning")
        .role(Role::Alert)
        .test_support()
        .aria_label(message.clone())
        .rounded(px(ALERT_RADIUS))
        .border_1()
        .border_color(danger.opacity(0.4))
        .bg(danger.opacity(0.1))
        .px_3()
        .py_2()
        .text_start(cx)
        .text_size(px(TEXT_UI))
        .line_height(relative(SHELL_LINE_HEIGHT))
        .child(lines(&message, danger, None, false, window, cx))
}

/// Each `\n`-separated line of `text` on its own line, with spans in
/// backticks set in the mono font, as chips on `chip` when given, and the
/// lines centred when `centered`.
/// Translations break long text into lines this way, since GPUI wraps Arabic
/// wrongly and a chip cannot sit inside wrapped text.
fn lines(
    text: &str,
    color: Hsla,
    chip: Option<Hsla>,
    centered: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let font = window.text_style().font();
    let mono = cx.theme().mono_font_family.clone();
    let mono_font = Font {
        family: mono.clone(),
        ..font.clone()
    };
    let column = if centered {
        v_flex().items_center()
    } else {
        v_flex()
    };
    column.children(text.split('\n').map(|line| {
        let parts = line
            .split('`')
            .enumerate()
            .filter(|(_, part)| !part.is_empty())
            .map(|(index, part)| (index % 2 == 1, part.to_owned()));
        if let Some(chip) = chip.filter(|_| line.contains('`')) {
            return l10n::row(cx)
                .max_w_full()
                .flex_wrap()
                .when(centered, |row| row.justify_center())
                .text_color(color)
                .children(parts.map(|(code, part)| {
                    if code {
                        div()
                            .px(px(CHIP_PADDING_X))
                            .py(px(CHIP_PADDING_Y))
                            .my(px(-CHIP_PADDING_Y))
                            .rounded(px(CHIP_RADIUS))
                            .bg(chip)
                            .font_family(mono.clone())
                            .child(part)
                    } else {
                        div().child(part)
                    }
                }))
                .into_any_element();
        }
        let mut plain = String::new();
        let mut runs = Vec::new();
        for (code, part) in parts {
            runs.push(TextRun {
                len: part.len(),
                font: if code {
                    mono_font.clone()
                } else {
                    font.clone()
                },
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
            plain.push_str(&part);
        }
        div()
            .max_w_full()
            .child(StyledText::new(plain).with_runs(runs))
            .into_any_element()
    }))
}

// Sizes from the official sign-in page in CSS pixels: `max-w-sm` column,
// `text-2xl` title on a 32 px line, `text-ui` 14 px body on a 1.6 line,
// field labels on the 15 px line box Chromium gives them, their glyphs 3 px
// lower in it than GPUI centres them, `text-sm` 13 px
// notes on a 1.3 line, `h-8` controls, `px-2.5` field padding, `rounded-md`
// alert, `rounded px-1 py-0.5` code chips, `space-y-6` between blocks,
// `space-y-4` in the form, `space-y-1.5` in a field, `disabled:opacity-50`, and
// disabled fields on `bg-input/50`, `dark:bg-input/80`.
const COLUMN_MAX_WIDTH: f32 = 384.;
const TITLE_SIZE: f32 = 24.;
const TITLE_LINE_HEIGHT: f32 = 32.;
const TEXT_UI: f32 = 14.;
const TEXT_UI_LINE_HEIGHT: f32 = 22.4;
const LABEL_LINE_HEIGHT: f32 = 15.;
const LABEL_GLYPH_DROP: f32 = 3.;
const EDGE_BAND: f32 = 40.;
const NOTE_SIZE: f32 = 13.;
const NOTE_LINE_HEIGHT: f32 = 1.3;
const CONTROL_HEIGHT: f32 = 32.;
const INPUT_PADDING_X: f32 = 10.;
const ALERT_RADIUS: f32 = 6.;
const BLOCK_GAP: f32 = 24.;
const FORM_GAP: f32 = 16.;
const FIELD_GAP: f32 = 6.;
const TITLE_GAP: f32 = 4.;
const CHIP_PADDING_X: f32 = 4.;
const CHIP_PADDING_Y: f32 = 2.;
const CHIP_RADIUS: f32 = 4.;
const DISABLED_OPACITY: f32 = 0.5;
const DISABLED_INPUT_FILL: f32 = 0.5;
const DISABLED_INPUT_FILL_DARK: f32 = 0.8;
/// Body text in the app shell sits on a 1.6 line (`index.css:2186-2190`).
const SHELL_LINE_HEIGHT: f32 = 1.6;

impl Render for SignInPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let can_submit = self.can_submit(cx);
        let code_background = cx.theme().muted;
        let label = if self.signing_in {
            t!("sign_in.signing_in")
        } else {
            t!("sign_in.sign_in")
        };
        let note = |text: String, chip: Option<Hsla>, centered: bool, window: &Window, cx: &App| {
            div()
                .text_size(px(NOTE_SIZE))
                .line_height(relative(NOTE_LINE_HEIGHT))
                .child(lines(&text, muted, chip, centered, window, cx))
        };
        let warning = compatibility::of(&self.request.url, cx)
            .and_then(compatibility::warning)
            .map(|warning| self.render_alert("sign-in-compatibility", warning, None, window, cx));
        let form = v_flex()
            .gap(px(FORM_GAP))
            .children(warning)
            .children(self.request.notice.as_ref().map(|notice| {
                self.render_alert(
                    "sign-in-notice",
                    notice.message(&self.request.url),
                    notice.detail(),
                    window,
                    cx,
                )
            }))
            .child(
                v_flex()
                    .gap(px(FIELD_GAP))
                    .child(self.render_field(
                        "username",
                        shared(t!("sign_in.username")),
                        &self.username,
                        cx,
                    ))
                    .child(div().id("username-hint").text_start(cx).child(note(
                        t!("sign_in.username_hint").into(),
                        None,
                        false,
                        window,
                        cx,
                    ))),
            )
            .child(self.render_field(
                "password",
                shared(t!("sign_in.password")),
                &self.password,
                cx,
            ))
            .children(self.problem.as_ref().map(|problem| {
                self.render_alert(
                    "sign-in-error",
                    problem.message(),
                    problem.detail(),
                    window,
                    cx,
                )
            }))
            .child(
                Button::new("sign-in")
                    .primary()
                    .w_full()
                    .h(px(CONTROL_HEIGHT))
                    .label(shared(label))
                    .disabled(!can_submit)
                    .when(!can_submit, |button| {
                        button
                            .bg(faded(cx.theme().button_primary, DISABLED_OPACITY, cx))
                            .text_color(faded(
                                cx.theme().button_primary_foreground,
                                DISABLED_OPACITY,
                                cx,
                            ))
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );
        let column = v_flex()
            .w_full()
            .max_w(px(COLUMN_MAX_WIDTH))
            .gap(px(BLOCK_GAP))
            .child(
                v_flex()
                    .items_center()
                    .gap(px(TITLE_GAP))
                    .child(
                        div()
                            .id("sign-in-heading")
                            .text_size(px(TITLE_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                Label::new(shared(t!("sign_in.heading")))
                                    .line_height(px(TITLE_LINE_HEIGHT)),
                            ),
                    )
                    .child(
                        Label::new(shared(t!("sign_in.welcome")))
                            .line_height(px(TEXT_UI_LINE_HEIGHT))
                            .text_color(muted),
                    ),
            )
            .child(form)
            .child(
                div()
                    .id("first-admin-note")
                    .w_full()
                    .text_center()
                    .child(note(
                        t!("sign_in.first_admin").into(),
                        Some(code_background),
                        true,
                        window,
                        cx,
                    )),
            );
        let server = self.request.url.clone();
        div()
            .id("sign-in-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .text_size(px(TEXT_UI))
            .line_height(px(TEXT_UI_LINE_HEIGHT))
            .child(
                v_flex()
                    .id("sign-in-page")
                    .test_support()
                    .w_full()
                    .min_h_full()
                    .px_4()
                    .child(div().flex_none().h(px(EDGE_BAND)))
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .child(column),
                    )
                    .child(
                        l10n::row(cx)
                            .flex_none()
                            .h(px(EDGE_BAND))
                            .justify_center()
                            .child(
                                Button::new("change-server")
                                    .ghost()
                                    .small()
                                    .label(shared(t!("sign_in.change_server")))
                                    .disabled(self.signing_in)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(SignInEvent::ChangeServer(server.clone()))
                                    })),
                            ),
                    ),
            )
    }
}
