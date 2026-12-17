//! Stop session from a row's menu: the confirmation naming the session
//! (`useSessionActions.tsx:388-436`), then the `stop_session` event, whose
//! failure a toast reports. The session and its history stay listed.

use std::ops::Range;

use gpui_kit::component::{
    ActiveTheme as _, FocusableExt as _, Icon, IconName, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    dialog::DialogFooter,
};
use gpui_kit::{
    AppContext as _, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::{SessionSidebar, SessionSidebarEvent, toast};
use crate::server::RequestError;
use crate::server::wire::SessionRow;
use crate::sessions::source::LoadError;
use crate::theme::AppColors;
use crate::{l10n, shared};

/// The dialog's width (`sm:max-w-sm`).
const WIDTH: f32 = 384.;
/// Its corners (`rounded-[30px]`).
const RADIUS: f32 = 30.;
/// Its padding (`p-6`).
const PADDING: f32 = 24.;
/// From the description to the buttons: the grid's `gap-4` and the
/// footer's `pt-4`.
const FOOTER_GAP: f32 = 32.;
/// The title: `text-[1.25em]` of the 14px UI text on a 32px line.
const TITLE_TEXT: f32 = 17.5;
const TITLE_LINE: f32 = 32.;
/// The description: the 14px UI text on its 1.6 line.
const BODY_TEXT: f32 = 14.;
const BODY_LINE: f32 = 22.4;
/// The close button (`size-9`, icon `size-5`).
const CLOSE_BUTTON: f32 = 36.;
const CLOSE_ICON: f32 = 20.;
/// The footer's buttons (`h-8 px-2.5`).
const BUTTON_HEIGHT: f32 = 32.;
const BUTTON_INSET: f32 = 10.;

impl SessionSidebar {
    /// Asks the owner to confirm stopping the session `id`, naming it. The
    /// clause about the runner and its side chats shows only for a session
    /// a host launched (`conversation.host_id`). Cancel, Escape and the
    /// close button send nothing.
    pub(super) fn confirm_stop(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, _)) = self.held(&id) else {
            return;
        };
        let hosted = row.host_id.as_deref().is_some_and(|host| !host.is_empty());
        let lines = named_lines(
            |session| {
                if hosted {
                    t!("sessions.stop_body_host", session = session).into()
                } else {
                    t!("sessions.stop_body", session = session).into()
                }
            },
            &label(row),
        );
        let body = shared(
            lines
                .iter()
                .map(|(line, _)| line.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        let lines: Vec<(SharedString, Option<Range<usize>>)> = lines
            .into_iter()
            .map(|(line, named)| (shared(line), named))
            .collect();
        let sidebar = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            let keyboard = window.last_input_was_keyboard();
            let theme = cx.theme();
            let colors = AppColors::of(cx);
            let (fg, muted, danger) = (
                theme.popover_foreground,
                theme.muted_foreground,
                theme.danger,
            );
            let tint = if theme.is_dark() { 1. } else { 0.5 };
            let sidebar = sidebar.clone();
            let id = id.clone();
            let split = lines.len() > 1;
            let text = lines.iter().enumerate().map(|(at, (line, named))| {
                div()
                    .id(SharedString::from(format!("stop-session-line-{at}")))
                    .test_support()
                    .when(split, |this| {
                        this.max_w_full()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                    })
                    .child(
                        StyledText::new(line.clone()).with_highlights(named.clone().map(|range| {
                            (
                                range,
                                // The official name is 500, which draws as
                                // regular on Linux; 600 is the nearest
                                // bundled weight (`fonts`).
                                HighlightStyle {
                                    font_weight: Some(FontWeight::SEMIBOLD),
                                    ..Default::default()
                                },
                            )
                        })),
                    )
            });
            dialog
                .w(px(WIDTH))
                .centered()
                .close_button(false)
                .p(px(PADDING))
                .gap(px(FOOTER_GAP))
                .rounded(px(RADIUS))
                .bg(colors.menu_surface)
                .border_color(colors.menu_border)
                .title(
                    l10n::row(cx)
                        .id("stop-session-title")
                        .w_full()
                        .test_support()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(TITLE_TEXT))
                                .line_height(px(TITLE_LINE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(shared(t!("sessions.stop_title"))),
                        )
                        .child(
                            Button::new("stop-session-close")
                                .ghost()
                                .icon(
                                    Icon::new(IconName::Close)
                                        .size(px(CLOSE_ICON))
                                        .text_color(muted),
                                )
                                .tab_index(1)
                                .focus_ring(keyboard)
                                .size(px(CLOSE_BUTTON))
                                .my(px((TITLE_LINE - CLOSE_BUTTON) / 2.))
                                .rounded(theme.radius_lg)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
                .child(
                    l10n::align_start(div().flex().flex_col(), cx)
                        .id("stop-session-body")
                        .aria_label(body.clone())
                        .test_support()
                        .text_size(px(BODY_TEXT))
                        .line_height(px(BODY_LINE))
                        .text_color(muted)
                        .children(text),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("stop-session-cancel")
                                .ghost()
                                .label(shared(t!("sessions.stop_cancel")))
                                .text_color(fg)
                                .focus_ring(keyboard)
                                .h(px(BUTTON_HEIGHT))
                                .px(px(BUTTON_INSET))
                                .rounded(theme.radius_lg)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("stop-session-confirm")
                                .custom(
                                    ButtonCustomVariant::new(cx)
                                        .color(danger.opacity(tint))
                                        .foreground(danger)
                                        .hover(danger.opacity(0.2 * tint + 0.1))
                                        .active(danger.opacity(0.2 * tint + 0.1)),
                                )
                                .label(shared(t!("sessions.stop_session")))
                                .focus_ring(keyboard)
                                .h(px(BUTTON_HEIGHT))
                                .px(px(BUTTON_INSET))
                                .rounded(theme.radius_lg)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    sidebar
                                        .update(cx, |this, cx| {
                                            this.stop_session(id.clone(), window, cx)
                                        })
                                        .ok();
                                }),
                        ),
                )
        });
    }

    /// Sends `stop_session` for the session `id` with the dialog already
    /// closed, as the official app does, then reads the list again. Once
    /// the server says it stopped, its runner is known offline, so the menu
    /// no longer offers Stop session. A failure is a toast with the
    /// server's reason, never a success, and the list is read again too, so
    /// the menu offers Stop only while the server still says it can.
    fn stop_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.stops.contains_key(&id) {
            return;
        }
        let source = self.source.clone();
        let work = cx.background_spawn({
            let id = id.clone();
            async move { source.stop_session(&id) }
        });
        let epoch = self.epoch;
        let task = cx.spawn_in(window, {
            let id = id.clone();
            async move |this, cx| {
                let stopped = work.await;
                this.update_in(cx, |this, window, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    this.stops.remove(&id);
                    cx.notify();
                    match stopped {
                        Ok(()) => {
                            this.runner_stopped.insert(id);
                            this.refresh(cx);
                        }
                        Err(error) => {
                            let failed = t!("sessions.stop_failed", reason = reason(&error));
                            window.push_notification(toast(shared(failed)), cx);
                            match error {
                                LoadError::Ended(ended) => {
                                    cx.emit(SessionSidebarEvent::SignInEnded(ended))
                                }
                                _ => this.refresh(cx),
                            }
                        }
                    }
                })
                .ok();
            }
        });
        self.stops.insert(id, task);
        cx.notify();
    }
}

/// Holds the name's place while the body is split into lines.
const NAME_SLOT: &str = "\u{E000}";

/// The lines of the body `body` writes around a session's name, each with
/// the range of `label` where `body` put it.
fn named_lines(body: impl Fn(&str) -> String, label: &str) -> Vec<(String, Option<Range<usize>>)> {
    let label = label.replace(['\r', '\n'], " ");
    body(NAME_SLOT)
        .split('\n')
        .map(|line| match line.find(NAME_SLOT) {
            Some(at) => (
                line.replacen(NAME_SLOT, &label, 1),
                Some(at..at + label.len()),
            ),
            None => (line.to_owned(), None),
        })
        .collect()
}

/// The session's name as its row shows it.
fn label(row: &SessionRow) -> String {
    row.title
        .clone()
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| t!("sessions.untitled").to_string())
}

/// What follows `Couldn't stop the session: `: the server's message, or
/// what the browser's `fetch` says when no answer came.
fn reason(error: &LoadError) -> String {
    match error {
        LoadError::Request(RequestError::Unreachable(_)) => t!("sessions.stop_no_answer").into(),
        other => other.message(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(lines: &[(String, Option<Range<usize>>)]) -> Vec<Option<&str>> {
        lines
            .iter()
            .map(|(line, named)| named.clone().map(|range| &line[range]))
            .collect()
    }

    #[test]
    fn the_name_is_bold_where_the_body_names_it_even_when_the_rest_holds_it_too() {
        let lines = named_lines(
            |session| format!("This terminates the running session for {session}. Kept."),
            "run",
        );
        let (line, named) = &lines[0];
        assert_eq!(named.clone(), Some(40..43), "{line}");
    }

    #[test]
    fn a_name_found_in_an_earlier_line_is_bold_only_on_its_own_line() {
        let lines = named_lines(
            |session| format!("يُنهي هذا الإجراء الجلسة الجارية لـ\n\u{200F}{session}\nمحفوظة."),
            "الجلسة",
        );
        assert_eq!(bold(&lines), [None, Some("الجلسة"), None]);
    }

    #[test]
    fn a_name_holding_a_line_break_stays_on_one_line() {
        let lines = named_lines(|session| format!("for\n{session}\nkept"), "two\nlines");
        assert_eq!(lines.len(), 3);
        assert_eq!(bold(&lines), [None, Some("two lines"), None]);
    }
}
