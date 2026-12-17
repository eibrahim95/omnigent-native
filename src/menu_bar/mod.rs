//! The application menu bar the official Linux window shows above the page
//! (`electron/src/main.js:4202-4564`): File, Edit, View, Go, Session,
//! Server, Window and Help, with the official Linux accelerators. GPUI on
//! Linux draws no menus, so `view` draws the bar in the window as neutral OS
//! chrome; macOS gets the same list as its native menu. Items whose feature
//! is not built yet stay in place, disabled.

mod view;

pub use view::{MenuBar, STRIP_HEIGHT};

use gpui_kit::component::input::{Copy, Cut, Delete, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, KeyBinding, Menu, MenuItem};
use rust_i18n::t;

use crate::app::{OpenSettings, Page, ShowPage};

gpui_kit::actions!(
    omnigent_native,
    [
        /// File > New Session (creating sessions comes with spec #16).
        NewSession,
        /// File > New Window.
        NewWindow,
        /// File > New Window on Different Server….
        NewWindowOnDifferentServer,
        /// File > New Terminal, with a session open.
        NewTerminal,
        /// File > Close: the focused window, as the app has no tabs.
        Close,
        /// File > Close Window.
        CloseWindow,
        /// File > Quit Omnigent.
        Quit,
        /// View > Reload: opens the open session again.
        Reload,
        /// View > Toggle Full Screen.
        ToggleFullScreen,
        /// Go > Back.
        GoBack,
        /// Go > Forward.
        GoForward,
        /// Go > Previous Tab.
        PreviousTab,
        /// Go > Next Tab.
        NextTab,
        /// Session > Pin Session.
        PinSession,
        /// Session > Archive Session.
        ArchiveSession,
        /// Server > Change Server….
        ChangeServer,
        /// Server > Sign Out of Server.
        SignOutOfServer,
        /// Window > Minimize.
        Minimize,
        /// Window > Zoom.
        Zoom,
        /// Help > Check for Updates….
        CheckForUpdates,
        /// F10: moves focus to the first menu, as on Linux.
        FocusMenuBar
    ]
);

/// What the window shows, which decides the items that can run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    /// A server is entered, so Settings exists.
    pub entered: bool,
    /// The entered server was signed in to through the app, so it can sign
    /// out of it (`canSignOutOfServer`, `main.js:3700-3705`).
    pub signed_in: bool,
}

/// Binds the official Linux accelerators the menus show
/// (`main.js:4264-4482`, Electron's role table); Settings keeps the app's
/// `Ctrl+Alt+,`. They apply wherever focus is, so every item shows its
/// accelerator; a text field's own Edit bindings take precedence inside it.
/// F10 moves focus to the first menu, as on Linux.
pub fn bind_keys(cx: &mut App) {
    if cfg!(target_os = "macos") {
        return;
    }
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewSession, None),
        KeyBinding::new("ctrl-shift-n", NewWindow, None),
        KeyBinding::new("ctrl-`", NewTerminal, None),
        KeyBinding::new("ctrl-w", Close, None),
        KeyBinding::new("ctrl-shift-w", CloseWindow, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-z", Undo, None),
        KeyBinding::new("ctrl-shift-z", Redo, None),
        KeyBinding::new("ctrl-x", Cut, None),
        KeyBinding::new("ctrl-c", Copy, None),
        KeyBinding::new("ctrl-v", Paste, None),
        KeyBinding::new("ctrl-a", SelectAll, None),
        KeyBinding::new("ctrl-r", Reload, None),
        KeyBinding::new("f11", ToggleFullScreen, None),
        KeyBinding::new("ctrl-[", GoBack, None),
        KeyBinding::new("ctrl-]", GoForward, None),
        KeyBinding::new("ctrl-shift-[", PreviousTab, None),
        KeyBinding::new("ctrl-shift-]", NextTab, None),
        KeyBinding::new("ctrl-alt-p", PinSession, None),
        KeyBinding::new("ctrl-shift-a", ArchiveSession, None),
        KeyBinding::new("ctrl-m", Minimize, None),
        KeyBinding::new("f10", FocusMenuBar, None),
    ]);
}

fn item(label: impl Into<gpui_kit::SharedString>, action: impl gpui_kit::Action) -> MenuItem {
    MenuItem::action(label, action)
}

fn unbuilt(label: impl Into<gpui_kit::SharedString>, action: impl gpui_kit::Action) -> MenuItem {
    item(label, action).disabled(true)
}

/// The menus, in the official order, for a window in `state`.
pub fn menus(state: MenuState) -> Vec<Menu> {
    let label = |key: &str| t!(key).to_string();
    vec![
        Menu::new(label("menu_bar.file")).items([
            item(label("menu_bar.new_session"), NewSession).disabled(!state.entered),
            item(label("menu_bar.new_window"), NewWindow),
            item(
                label("menu_bar.new_window_on_different_server"),
                NewWindowOnDifferentServer,
            ),
            MenuItem::separator(),
            unbuilt(label("menu_bar.new_terminal"), NewTerminal),
            MenuItem::separator(),
            item(label("menu_bar.settings"), OpenSettings).disabled(!state.entered),
            MenuItem::separator(),
            item(label("menu_bar.close"), Close),
            item(label("menu_bar.close_window"), CloseWindow),
            MenuItem::separator(),
            item(label("menu_bar.quit"), Quit),
        ]),
        Menu::new(label("menu_bar.edit")).items([
            item(label("menu_bar.undo"), Undo),
            item(label("menu_bar.redo"), Redo),
            MenuItem::separator(),
            item(label("menu_bar.cut"), Cut),
            item(label("menu_bar.copy"), Copy),
            item(label("menu_bar.paste"), Paste),
            item(label("menu_bar.delete"), Delete),
            item(label("menu_bar.select_all"), SelectAll),
        ]),
        Menu::new(label("menu_bar.view")).items([
            item(label("menu_bar.reload"), Reload),
            MenuItem::separator(),
            item(label("menu_bar.toggle_full_screen"), ToggleFullScreen),
        ]),
        Menu::new(label("menu_bar.go")).items([
            unbuilt(label("menu_bar.back"), GoBack),
            unbuilt(label("menu_bar.forward"), GoForward),
            MenuItem::separator(),
            unbuilt(label("menu_bar.previous_tab"), PreviousTab),
            unbuilt(label("menu_bar.next_tab"), NextTab),
        ]),
        Menu::new(label("menu_bar.session")).items([
            unbuilt(label("menu_bar.pin_session"), PinSession),
            unbuilt(label("menu_bar.archive_session"), ArchiveSession),
        ]),
        Menu::new(label("menu_bar.server")).items([
            item(label("menu_bar.change_server"), ChangeServer),
            item(label("menu_bar.sign_out_of_server"), SignOutOfServer).disabled(!state.signed_in),
        ]),
        Menu::new(label("menu_bar.window")).items([
            item(label("menu_bar.minimize"), Minimize),
            item(label("menu_bar.zoom"), Zoom),
        ]),
        Menu::new(label("menu_bar.help")).items([
            unbuilt(label("menu_bar.check_for_updates"), CheckForUpdates),
            MenuItem::separator(),
            item(label("menu_bar.about"), ShowPage(Page::About)),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Menu, MenuItem};

    use super::{MenuState, menus};

    /// An item as `(label, enabled)`, `None` for a separator.
    type Row = Option<(String, bool)>;

    /// Each menu's name and its items.
    fn listed(menus: Vec<Menu>) -> Vec<(String, Vec<Row>)> {
        menus
            .into_iter()
            .map(|menu| {
                let items = menu
                    .items
                    .into_iter()
                    .map(|item| match item {
                        MenuItem::Separator => None,
                        MenuItem::Action { name, disabled, .. } => {
                            Some((name.to_string(), !disabled))
                        }
                        _ => panic!("only actions and separators"),
                    })
                    .collect();
                (menu.name.to_string(), items)
            })
            .collect()
    }

    #[test]
    fn menu_bar_lists_the_official_linux_menus_in_order() {
        let names: Vec<_> = listed(menus(MenuState::default()))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "File", "Edit", "View", "Go", "Session", "Server", "Window", "Help"
            ]
        );
    }

    #[test]
    fn menu_bar_settings_runs_only_with_a_server_entered() {
        for entered in [false, true] {
            let file = listed(menus(MenuState {
                entered,
                signed_in: false,
            }))
            .remove(0)
            .1;
            assert_eq!(file[6], Some(("Settings…".to_owned(), entered)));
        }
    }

    #[test]
    fn menu_bar_sign_out_runs_only_for_a_server_signed_in_to() {
        for signed_in in [false, true] {
            let server = listed(menus(MenuState {
                entered: true,
                signed_in,
            }))
            .remove(5);
            assert_eq!(server.0, "Server");
            assert_eq!(
                server.1[1],
                Some(("Sign Out of Server".to_owned(), signed_in))
            );
        }
    }

    #[test]
    fn menu_bar_items_whose_feature_is_not_built_are_disabled() {
        let all = listed(menus(MenuState {
            entered: true,
            signed_in: false,
        }));
        let enabled = |menu: &str| -> Vec<(String, bool)> {
            all.iter()
                .find(|(name, _)| name == menu)
                .unwrap()
                .1
                .iter()
                .flatten()
                .cloned()
                .collect()
        };
        let pairs = |items: &[(&str, bool)]| -> Vec<(String, bool)> {
            items.iter().map(|(l, e)| ((*l).to_owned(), *e)).collect()
        };
        assert_eq!(
            enabled("File"),
            pairs(&[
                ("New Session", true),
                ("New Window", true),
                ("New Window on Different Server…", true),
                ("New Terminal", false),
                ("Settings…", true),
                ("Close", true),
                ("Close Window", true),
                ("Quit Omnigent", true),
            ])
        );
        assert_eq!(
            enabled("Edit"),
            pairs(&[
                ("Undo", true),
                ("Redo", true),
                ("Cut", true),
                ("Copy", true),
                ("Paste", true),
                ("Delete", true),
                ("Select All", true),
            ])
        );
        assert_eq!(
            enabled("View"),
            pairs(&[("Reload", true), ("Toggle Full Screen", true)])
        );
        assert_eq!(
            enabled("Go"),
            pairs(&[
                ("Back", false),
                ("Forward", false),
                ("Previous Tab", false),
                ("Next Tab", false),
            ])
        );
        assert_eq!(
            enabled("Session"),
            pairs(&[("Pin Session", false), ("Archive Session", false)])
        );
        assert_eq!(
            enabled("Server"),
            pairs(&[("Change Server…", true), ("Sign Out of Server", false)])
        );
        assert_eq!(
            enabled("Window"),
            pairs(&[("Minimize", true), ("Zoom", true)])
        );
        assert_eq!(
            enabled("Help"),
            pairs(&[("Check for Updates…", false), ("About Omnigent", true)])
        );
    }

    #[test]
    fn menu_bar_separators_fall_where_the_official_template_has_them() {
        let all = listed(menus(MenuState::default()));
        let gaps = |menu: usize| -> Vec<usize> {
            all[menu]
                .1
                .iter()
                .enumerate()
                .filter(|(_, item)| item.is_none())
                .map(|(ix, _)| ix)
                .collect()
        };
        assert_eq!(gaps(0), [3, 5, 7, 10]);
        assert_eq!(gaps(1), [2]);
        assert_eq!(gaps(3), [2]);
        assert_eq!(gaps(7), [1]);
    }
}
