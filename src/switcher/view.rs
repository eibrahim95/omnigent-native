//! The switcher overlay (`RecentSessionsSwitcher`,
//! `shell/RecentSessionsSwitcher.tsx:178-219`).

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ModifiersChangedEvent, ParentElement as _, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, px, relative,
};
use rust_i18n::t;

use super::model::{Gesture, Visits};
use crate::l10n;
use crate::sessions::{SessionSidebar, status_badge_as};
use crate::shared;
use crate::theme::AppColors;

gpui_kit::actions!(
    omnigent_native,
    [
        /// Opens the switcher, or highlights the next row (Ctrl+Tab).
        NextSession,
        /// Opens the switcher backwards, or highlights the row before
        /// (Ctrl+Shift+Tab).
        PreviousSession,
        /// Closes the switcher without switching (Esc).
        CancelSwitch,
        /// Opens the highlighted session (Enter).
        AcceptSwitch
    ]
);

/// The switcher's key context, where its keys apply.
pub const SWITCHER_CONTEXT: &str = "SessionSwitcher";

/// The official dialog's width (`sm:max-w-lg`) and top (`top-1/4`).
const WIDTH: f32 = 512.;
const TOP: f32 = 0.25;
const RADIUS: f32 = 12.;
/// The command list's padding and a row's start padding (`pl-6`).
const INSET: f32 = 4.;
const ITEM_START: f32 = 24.;
const ITEM_RADIUS: f32 = 8.;
const UI_TEXT: f32 = 14.;
const SMALL_TEXT: f32 = 13.;
const XS_TEXT: f32 = 12.;
/// The page behind the dialog (`bg-background/70`).
const BACKDROP: f32 = 0.7;

/// The switcher's keys. Ctrl+Tab applies everywhere in the window; the rest
/// only while the switcher is open.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        gpui_kit::KeyBinding::new("ctrl-tab", NextSession, None),
        gpui_kit::KeyBinding::new("ctrl-shift-tab", PreviousSession, None),
        gpui_kit::KeyBinding::new("tab", NextSession, Some(SWITCHER_CONTEXT)),
        gpui_kit::KeyBinding::new("shift-tab", PreviousSession, Some(SWITCHER_CONTEXT)),
        gpui_kit::KeyBinding::new("down", NextSession, Some(SWITCHER_CONTEXT)),
        gpui_kit::KeyBinding::new("up", PreviousSession, Some(SWITCHER_CONTEXT)),
        gpui_kit::KeyBinding::new("escape", CancelSwitch, Some(SWITCHER_CONTEXT)),
        gpui_kit::KeyBinding::new("enter", AcceptSwitch, Some(SWITCHER_CONTEXT)),
    ]);
}

pub enum SwitcherEvent {
    /// Open this session in the window.
    Open(String),
    /// Close the switcher; nothing changes.
    Dismiss,
}

pub struct SessionSwitcher {
    gesture: Gesture,
    sessions: Entity<SessionSidebar>,
    focus: FocusHandle,
    /// Released or cancelled: later keys do nothing.
    done: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SwitcherEvent> for SessionSwitcher {}

impl SessionSwitcher {
    /// Opens the switcher on `visits`, the open session being `current`,
    /// or gives none when no session is eligible.
    pub fn open(
        visits: &Visits,
        current: Option<&str>,
        forward: bool,
        sessions: Entity<SessionSidebar>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let gesture = {
            let list = sessions.read(cx);
            Gesture::open(visits, current, forward, |id| list.switch_row(id).is_some())?
        };
        Some(cx.new(|cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let subscriptions = vec![
                cx.observe(&sessions, |this: &mut Self, sessions, cx| {
                    let list = sessions.read(cx);
                    if !this.gesture.prune(|id| list.switch_row(id).is_some()) {
                        this.finish(None, cx);
                    }
                    cx.notify();
                }),
                cx.on_blur(&focus, window, |this, _, cx| this.finish(None, cx)),
                cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.finish(None, cx);
                    }
                }),
            ];
            Self {
                gesture,
                sessions,
                focus,
                done: false,
                _subscriptions: subscriptions,
            }
        }))
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        let list = self.sessions.read(cx);
        if !self.gesture.prune(|id| list.switch_row(id).is_some()) {
            return self.finish(None, cx);
        }
        self.gesture.step(forward);
        cx.notify();
    }

    /// Opens the highlighted session if it is still live and not the one
    /// open; closes either way.
    fn accept(&mut self, cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        let list = self.sessions.read(cx);
        let target = self.gesture.commit(|id| list.switch_row(id).is_some());
        self.finish(target, cx);
    }

    fn finish(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        cx.emit(match target {
            Some(id) => SwitcherEvent::Open(id),
            None => SwitcherEvent::Dismiss,
        });
    }

    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.modifiers.control {
            self.accept(cx);
        }
    }

    fn render_row(
        &self,
        at: usize,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let row = self.sessions.read(cx).switch_row(id)?;
        let theme = cx.theme();
        let (fg, muted, hover) = (theme.foreground, theme.muted_foreground, theme.muted);
        let highlighted = self.gesture.highlighted() == Some(id);
        let current = self.gesture.is_current(id);
        let (point, open) = (id.to_owned(), id.to_owned());
        Some(
            l10n::row(cx)
                .id(SharedString::from(format!("switcher-row-{at}")))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(shared(row.title.clone()))
                .aria_selected(highlighted)
                .when(current, |this| {
                    this.aria_description(shared(t!("switcher.current")))
                })
                .items_center()
                .gap_2()
                .ps(px(ITEM_START), cx)
                .pe(px(8.), cx)
                .py(px(6.))
                .rounded(px(ITEM_RADIUS))
                .text_size(px(UI_TEXT))
                .line_height(relative(1.6))
                .text_color(fg)
                .cursor_pointer()
                .when(highlighted, |this| this.bg(hover))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && !this.done {
                        this.gesture.point(&point);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.gesture.point(&open);
                    this.accept(cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start(cx)
                        .child(row.title),
                )
                .when_some(row.project, |this, project| {
                    this.child(
                        div()
                            .id(SharedString::from(format!("switcher-project-{at}")))
                            .test_support()
                            .aria_label(shared(project.clone()))
                            .flex_shrink_0()
                            .max_w(px(160.))
                            .truncate()
                            .text_size(px(SMALL_TEXT))
                            .text_color(muted)
                            .child(project),
                    )
                })
                .when_some(row.status, |this, status| {
                    this.child(status_badge_as(
                        SharedString::from(format!("switcher-status-{at}")),
                        status,
                        cx,
                    ))
                })
                .child(div().flex_shrink_0().size(px(16.)).when(current, |this| {
                    this.child(Icon::new(IconName::Check).size(px(16.)).text_color(fg))
                }))
                .into_any_element(),
        )
    }
}

impl Render for SessionSwitcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = AppColors::of(cx);
        let theme = cx.theme();
        let (muted, border, backdrop) = (
            theme.muted_foreground,
            theme.border,
            theme.background.opacity(BACKDROP),
        );
        let ids: Vec<String> = self.gesture.rows().to_vec();
        let rows: Vec<_> = ids
            .iter()
            .enumerate()
            .filter_map(|(at, id)| self.render_row(at, id, cx))
            .collect();
        let heading = shared(t!("switcher.heading"));
        let top = window.viewport_size().height * TOP;
        div()
            .id("switcher")
            .test_support()
            .key_context(SWITCHER_CONTEXT)
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(|this, _: &NextSession, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousSession, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &CancelSwitch, _, cx| this.finish(None, cx)))
            .on_action(cx.listener(|this, _: &AcceptSwitch, _, cx| this.accept(cx)))
            .absolute()
            .inset_0()
            .bg(backdrop)
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish(None, cx)),
            )
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .id("switcher-dialog")
                    .test_support()
                    .role(Role::Dialog)
                    .aria_label(heading.clone())
                    .occlude()
                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation()
                    })
                    .mt(top)
                    .w(px(WIDTH))
                    .max_w_full()
                    .h_auto()
                    .self_start()
                    .overflow_hidden()
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(colors.menu_border)
                    .bg(colors.menu_surface)
                    .shadow_lg()
                    .child(
                        v_flex()
                            .id("switcher-list")
                            .test_support()
                            .role(Role::ListBox)
                            .aria_label(heading.clone())
                            .p(px(INSET))
                            .child(
                                div()
                                    .px_2()
                                    .py(px(6.))
                                    .text_size(px(XS_TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted)
                                    .text_start(cx)
                                    .child(heading),
                            )
                            .children(rows),
                    )
                    .child(
                        div()
                            .id("switcher-hint")
                            .test_support()
                            .border_t_1()
                            .border_color(border)
                            .px_3()
                            .py_2()
                            .text_size(px(XS_TEXT))
                            .text_color(muted)
                            .text_start(cx)
                            .child(shared(t!("switcher.hint"))),
                    ),
            )
    }
}
