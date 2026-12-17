//! A session New session is starting, before the server has named it: the
//! official temp view (`/c/temp:<token>`, `NewChatDialog.tsx:6636-6660`).
//! Its header names the prompt and offers nothing until the session starts
//! (`ChatHeader.tsx:258`), the prompt waits in its bubble under the Working
//! row, and the composer shows the queued placeholder with nothing to type.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, TestSupportExt as _, Window, canvas, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::WORKING_ROTATION;
use super::view::{
    ACTIONS_BUTTON, ACTIONS_ICON, COLUMN_TOP, COLUMN_WIDTH, LINE, ROW_GAP, SMALL, SMALL_LINE, TEXT,
    USER_BUBBLE_WIDTH, breadcrumb, column_gutter, disabled_view_toggle, header, working_label,
    working_row,
};
use crate::composer::Composer;
use crate::sessions::lucide;
use crate::{l10n, menu, shared};

pub enum PendingEvent {
    /// The viewer gave up on a start whose answer never came.
    Discard,
}

/// What the pending view shows of the draft being started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingPrompt {
    /// The header's title: the prompt, or "New session" for files alone.
    pub title: String,
    pub text: String,
    /// The draft's files, by name.
    pub files: Vec<String>,
}

pub struct PendingPage {
    prompt: PendingPrompt,
    composer: Entity<Composer>,
    /// The server's answer to the create was lost: the session may still
    /// start, and the viewer may give up on it.
    unconfirmed: bool,
    tick: u64,
    /// The pane's width as last drawn, which sets the column's gutter.
    pane: Rc<Cell<Pixels>>,
    /// The sidebar is closed, so the header leaves room for Open sidebar.
    pub sidebar_closed: bool,
    _rotate: Task<()>,
}

impl EventEmitter<PendingEvent> for PendingPage {}

impl PendingPage {
    pub fn new(prompt: PendingPrompt, composer: Entity<Composer>, cx: &mut Context<Self>) -> Self {
        let rotate = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WORKING_ROTATION).await;
                if this
                    .update(cx, |this, cx| {
                        this.tick += 1;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        Self {
            prompt,
            composer,
            unconfirmed: false,
            tick: 0,
            pane: Rc::new(Cell::new(px(0.))),
            sidebar_closed: false,
            _rotate: rotate,
        }
    }

    pub fn prompt(&self) -> &PendingPrompt {
        &self.prompt
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn is_unconfirmed(&self) -> bool {
        self.unconfirmed
    }

    /// The create's answer was lost: says the session may still start, and
    /// offers to give up on it.
    pub fn set_unconfirmed(&mut self, unconfirmed: bool, cx: &mut Context<Self>) {
        self.unconfirmed = unconfirmed;
        cx.notify();
    }

    fn render_actions(&self, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        div()
            .id("transcript-actions-pending")
            .child(
                Button::new("transcript-actions")
                    .ghost()
                    .size(px(ACTIONS_BUTTON))
                    .rounded(px(menu::ROW_RADIUS))
                    .icon(Icon::new(IconName::Ellipsis).size(px(ACTIONS_ICON)))
                    .text_color(muted)
                    .accessibility_label(shared(t!("transcript.actions")))
                    .tooltip(shared(t!("transcript.available_when_started")))
                    .disabled(true),
            )
            .into_any_element()
    }

    fn render_bubble(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted_fg) = (theme.foreground, theme.muted_foreground);
        let text = self.prompt.text.trim().to_owned();
        let files = self.prompt.files.iter().enumerate().map(|(at, name)| {
            l10n::row(cx)
                .id(SharedString::from(format!("pending-file-{at}")))
                .test_support()
                .items_center()
                .gap(px(6.))
                .text_size(px(SMALL))
                .line_height(px(SMALL_LINE))
                .text_color(muted_fg)
                .child(lucide("paperclip").size(px(14.)).flex_shrink_0())
                .child(div().min_w_0().truncate().child(name.clone()))
        });
        l10n::row(cx)
            .w_full()
            .justify_end()
            .child(
                div()
                    .id("pending-prompt")
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(shared(if text.is_empty() {
                        self.prompt.title.clone()
                    } else {
                        text.clone()
                    }))
                    .max_w(px(USER_BUBBLE_WIDTH))
                    .min_w_0()
                    .m(px(-1.))
                    .rounded(px(15.4))
                    .border_1()
                    .border_color(theme.border.opacity(0.6))
                    .child(
                        v_flex()
                            .gap_1()
                            .px_3()
                            .py_2()
                            .rounded(px(14.4))
                            .bg(theme.muted)
                            .text_size(px(TEXT))
                            .line_height(px(LINE))
                            .text_color(fg)
                            .children(files)
                            .when(!text.is_empty(), |this| {
                                this.child(div().text_start(cx).child(text))
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_unconfirmed(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        l10n::row(cx)
            .id("pending-unconfirmed")
            .test_support()
            .role(Role::Status)
            .items_center()
            .gap_3()
            .text_size(px(SMALL))
            .line_height(px(SMALL_LINE))
            .text_color(muted_fg)
            .child(div().min_w_0().child(shared(t!("new_session.unconfirmed"))))
            .child(
                Button::new("pending-discard")
                    .outline()
                    .xsmall()
                    .label(shared(t!("new_session.discard")))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PendingEvent::Discard))),
            )
            .into_any_element()
    }
}

impl Render for PendingPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gutter = column_gutter(self.pane.get(), window);
        let pane = self.pane.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if pane.replace(bounds.size.width) != bounds.size.width {
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let actions = self.render_actions(cx);
        let crumb = breadcrumb(self.prompt.title.clone(), false, Some(actions), cx);
        let label = working_label(self.tick);
        let working = working_row(
            label,
            t!("transcript.working_labels.working").to_string(),
            cx,
        );
        let unconfirmed = self.unconfirmed.then(|| self.render_unconfirmed(cx));
        v_flex()
            .id("transcript-pending")
            .test_support()
            .relative()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(measure)
                    .child(
                        v_flex()
                            .id("transcript-column")
                            .test_support()
                            .w_full()
                            .max_w(px(COLUMN_WIDTH))
                            .px(gutter)
                            .mx_auto()
                            .pt(px(COLUMN_TOP))
                            .gap(px(ROW_GAP))
                            .child(self.render_bubble(cx))
                            .child(working)
                            .children(unconfirmed),
                    )
                    .child(header(
                        Some(crumb),
                        Some(disabled_view_toggle(cx)),
                        None,
                        self.sidebar_closed,
                        cx,
                    )),
            )
            .child(self.composer.clone())
    }
}
