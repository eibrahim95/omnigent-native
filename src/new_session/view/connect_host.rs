//! Connect new host, the host menu's last row, and the "Connect a host"
//! dialog it opens: the `omni host` command for this server, with a copy
//! button (`ConnectHostInstructions` and its dialog,
//! `NewChatDialog.tsx:618-668`, `:8140-8156`, `:8670-8683`;
//! `CliCommandBlock.tsx`).

use std::time::Duration;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, FocusableExt as _, Icon, IconName, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, TestSupportExt as _, Window, div, px,
};
use rust_i18n::t;

use super::{NewSessionPage, menu_row};
use crate::l10n;
use crate::menu;
use crate::server::ServerUrl;
use crate::shared;
use crate::theme::AppColors;

/// The dialog's width (`sm:max-w-lg`).
const WIDTH: f32 = 512.;
/// Its corners (`rounded-[30px]`) and padding (`p-6`).
const RADIUS: f32 = 30.;
const PADDING: f32 = 24.;
/// From the title to the instructions (`gap-4`).
const GAP: f32 = 16.;
/// The title: `text-[1.25em]` of the 14 px UI text on a 32 px line.
const TITLE_TEXT: f32 = 17.5;
const TITLE_LINE: f32 = 32.;
/// The close button (`size-9`, icon `size-5`).
const CLOSE_BUTTON: f32 = 36.;
const CLOSE_ICON: f32 = 20.;
/// The dashed box (`rounded-lg p-4 gap-4`).
const BOX_RADIUS: f32 = 8.;
const BOX_PADDING: f32 = 16.;
/// `text-sm`: one pixel under the UI text, on its 1.3 line.
const SMALL_TEXT: f32 = 13.;
const SMALL_LINE: f32 = 17.;
/// The command block (`rounded-md px-3 py-2 gap-2`) and its copy button
/// (`size-7`, icon `size-3.5`).
const BLOCK_RADIUS: f32 = 6.;
const COPY_BUTTON: f32 = 28.;
const COPY_ICON: f32 = 14.;
/// How long a copy shows as done (`useCopy`, 2000 ms).
const COPIED_FOR: Duration = Duration::from_secs(2);
/// The row's plus (`size-4`).
const PLUS: f32 = 16.;

/// The command that connects a machine to `server` as a host:
/// `omni host --server <url>`, the URL single-quoted for a POSIX shell
/// (`quoteShellArgument`, `web/src/lib/shell.ts`). The URL is the server's
/// origin with no trailing slash, as `getCliServerUrl` gives it.
pub fn host_command(server: &ServerUrl) -> String {
    let url = server.as_str().trim_end_matches('/');
    format!("omni host --server {}", quote_shell_argument(url))
}

fn quote_shell_argument(value: &str) -> String {
    format!("'{}'", value.replace('\'', r#"'"'"'"#))
}

impl NewSessionPage {
    /// The separator and "Connect new host" row that close the host menu.
    /// They show even with no hosts, so a new user is never stuck.
    pub(super) fn render_connect_host_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let label = shared(t!("new_session.connect_new_host"));
        div()
            .flex()
            .flex_col()
            .child(menu::separator(4., 4., cx))
            .child(
                menu_row!("new-session-connect-host", cx)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .text_color(muted_fg)
                    .child(
                        Icon::new(IconName::Plus)
                            .size(px(PLUS))
                            .text_color(muted_fg),
                    )
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_menu(cx);
                        this.connect_host(window, cx);
                    })),
            )
            .into_any_element()
    }

    /// Opens "Connect a host" for this page's server.
    fn connect_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = shared(host_command(self.source.server()));
        window.open_dialog(cx, move |dialog, window, cx| {
            let keyboard = window.last_input_was_keyboard();
            let theme = cx.theme();
            let colors = AppColors::of(cx);
            let (fg, muted_fg) = (theme.popover_foreground, theme.muted_foreground);
            dialog
                .w(px(WIDTH))
                .centered()
                .close_button(false)
                .p(px(PADDING))
                .gap(px(GAP))
                .rounded(px(RADIUS))
                .bg(colors.menu_surface)
                .border_color(colors.menu_border)
                .title(
                    l10n::row(cx)
                        .id("connect-host-title")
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
                                .child(shared(t!("new_session.connect_host_title"))),
                        )
                        .child(
                            Button::new("connect-host-close")
                                .ghost()
                                .icon(
                                    Icon::new(IconName::Close)
                                        .size(px(CLOSE_ICON))
                                        .text_color(muted_fg),
                                )
                                .tab_index(1)
                                .focus_ring(keyboard)
                                .size(px(CLOSE_BUTTON))
                                .my(px((TITLE_LINE - CLOSE_BUTTON) / 2.))
                                .rounded(theme.radius_lg)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
                .child(instructions(command.clone(), keyboard, cx))
        });
    }
}

/// The dashed box: what to do, then the command block.
fn instructions(command: SharedString, keyboard: bool, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let hint = shared(t!("new_session.connect_host_hint"));
    div()
        .id("connect-host-instructions")
        .test_support()
        .flex()
        .flex_col()
        .gap(px(BOX_PADDING))
        .p(px(BOX_PADDING))
        .rounded(px(BOX_RADIUS))
        .border_1()
        .border_dashed()
        .border_color(theme.border)
        .child(
            div()
                .id("connect-host-hint")
                .test_support()
                .text_start(cx)
                .text_size(px(SMALL_TEXT))
                .line_height(px(SMALL_LINE))
                .text_color(theme.muted_foreground)
                .aria_label(hint.clone())
                .child(hint),
        )
        .child(
            l10n::row(cx)
                .w_full()
                .items_center()
                .gap(px(8.))
                .ps(px(12.), cx)
                .pe(px(12.), cx)
                .py(px(8.))
                .rounded(px(BLOCK_RADIUS))
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .child(
                    div()
                        .id("connect-host-command")
                        .test_support()
                        .role(Role::Code)
                        .aria_label(command.clone())
                        .flex_1()
                        .min_w_0()
                        .text_start(cx)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(SMALL_TEXT))
                        .line_height(px(SMALL_LINE))
                        .text_color(theme.foreground)
                        .child(command.clone()),
                )
                .child(CopyCommand { command, keyboard }),
        )
}

/// The block's copy button: copies the command and shows a check for 2 s.
#[derive(IntoElement)]
struct CopyCommand {
    command: SharedString,
    keyboard: bool,
}

#[derive(Default)]
struct Copied {
    on: bool,
    _reset: Option<Task<()>>,
}

impl gpui_kit::RenderOnce for CopyCommand {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("connect-host-copied", cx, |_, _| Copied::default());
        let on = state.read(cx).on;
        let label = if on {
            t!("new_session.connect_host_copied")
        } else {
            t!("new_session.connect_host_copy")
        };
        let command = self.command;
        Button::new("connect-host-copy")
            .ghost()
            .icon(
                Icon::new(if on { IconName::Check } else { IconName::Copy })
                    .size(px(COPY_ICON))
                    .text_color(cx.theme().foreground),
            )
            .accessibility_label(shared(label))
            .focus_ring(self.keyboard)
            .size(px(COPY_BUTTON))
            .flex_shrink_0()
            .rounded(px(BLOCK_RADIUS))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
                let weak = state.downgrade();
                let reset = cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    weak.update(cx, |copied, cx| {
                        copied.on = false;
                        cx.notify();
                    })
                    .ok();
                });
                state.update(cx, |copied, cx| {
                    copied.on = true;
                    copied._reset = Some(reset);
                    cx.notify();
                });
            })
    }
}

#[cfg(test)]
mod tests {
    use super::host_command;
    use crate::server::ServerUrl;

    #[test]
    fn the_command_names_the_server_origin_quoted() {
        let server = ServerUrl::parse("localhost:6767").unwrap();
        assert_eq!(
            host_command(&server),
            "omni host --server 'http://localhost:6767'"
        );
        let server = ServerUrl::parse("https://omni.example.com/ignored/path").unwrap();
        assert_eq!(
            host_command(&server),
            "omni host --server 'https://omni.example.com'"
        );
    }

    #[test]
    fn a_quote_in_the_argument_is_closed_escaped_and_reopened() {
        assert_eq!(super::quote_shell_argument("a'b"), r#"'a'"'"'b'"#);
    }
}
