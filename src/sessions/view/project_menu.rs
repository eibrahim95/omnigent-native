//! A project folder's header: its name, and while the pointer is over it,
//! its actions button has keyboard focus or its menu is open, the buttons
//! after the name (`ProjectFolderActions`, `Sidebar.tsx:7524-7559`) and the
//! "…" menu (`ProjectFolderMenu`, `Sidebar.tsx:8060-8099`), which mutes or
//! unmutes the whole project.

use std::collections::HashSet;

use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
};
use gpui_kit::{
    Anchor, AppContext as _, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, anchored, deferred, div, prelude::FluentBuilder as _,
    px, transparent_black,
};
use rust_i18n::t;

use super::mute::{self, StillSaving};
use super::{
    ListState, MutedExt as _, ROW_BUTTON, ROW_BUTTON_GAP, ROW_BUTTON_ICON, ROW_BUTTONS_INSET,
    ROW_HEIGHT, ROW_INSET, ROW_RADIUS, SessionSidebar, SessionSidebarEvent, icon_box, lucide,
    row_frame, toast,
};
use crate::server::wire::Project;
use crate::sessions::model;
use crate::sessions::source::{LoadError, NotSaved};
use crate::{l10n, menu, shared};

/// The project menu's least width (`min-w-40`).
const PROJECT_MENU_MIN_WIDTH: f32 = 160.;
/// The room a folder's name leaves its buttons while they show (`pr-14`).
const FOLDER_BUTTONS_RESERVE: f32 = 56.;

type Config = serde_json::Map<String, serde_json::Value>;

/// The menu of the project `name`, with the highlighted item, by its place
/// in the menu, and the project's stored config, read when the menu opens
/// so a save keeps every other default (`useProjectConfig`,
/// `useConversations.ts:3290-3297`).
pub(super) struct ProjectMenu {
    name: String,
    highlighted: Option<usize>,
    config: StoredConfig,
}

enum StoredConfig {
    Loading,
    Loaded(Config),
    Failed,
}

/// An item of the project menu. The design's menu holds only the mute
/// item (decision S21-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectAction {
    Mute { muted: bool },
}

impl SessionSidebar {
    /// Gives each folder's actions button its focus handle, and closes the
    /// menu of a folder that is gone.
    pub(super) fn sync_folder_focus(&mut self, cx: &mut Context<Self>) {
        let names: HashSet<String> = match &self.state {
            ListState::Loaded(first) => first
                .projects
                .iter()
                .map(|project| project.name.clone())
                .collect(),
            _ => HashSet::new(),
        };
        self.folder_actions_focus
            .retain(|name, _| names.contains(name));
        if self
            .project_menu
            .as_ref()
            .is_some_and(|menu| !names.contains(&menu.name))
        {
            self.project_menu = None;
        }
        for name in names {
            self.folder_actions_focus
                .entry(name)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    fn project_named(&self, name: &str) -> Option<&Project> {
        let ListState::Loaded(first) = &self.state else {
            return None;
        };
        first.projects.iter().find(|project| project.name == name)
    }

    /// The items of `project`'s menu. Mute shows only where the server
    /// reports each project's mute (`Sidebar.tsx:7711-7718`).
    fn project_actions(&self, project: &Project) -> Vec<ProjectAction> {
        self.info
            .as_ref()
            .is_some_and(|info| info.project_mute)
            .then(|| ProjectAction::Mute {
                muted: model::is_project_muted(project),
            })
            .into_iter()
            .collect()
    }

    /// Whether `menu`'s items can be chosen: the mute waits for the config
    /// it merges onto (`Sidebar.tsx:7720-7724`).
    fn project_action_enabled(menu: &ProjectMenu) -> bool {
        matches!(menu.config, StoredConfig::Loaded(_))
    }

    /// Opens the menu of the project `name` with nothing highlighted and
    /// reads its config; a second press closes it.
    fn toggle_project_menu(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .project_menu
            .as_ref()
            .is_some_and(|menu| menu.name == name)
        {
            self.close_project_menu(window, cx);
            return;
        }
        let Some(id) = self.project_named(&name).map(|project| project.id.clone()) else {
            return;
        };
        self.row_menu = None;
        self.project_menu = Some(ProjectMenu {
            name: name.clone(),
            highlighted: None,
            config: if id.is_some() {
                StoredConfig::Loading
            } else {
                StoredConfig::Loaded(Config::new())
            },
        });
        self.project_menu_focus.focus(window, cx);
        self._project_config = id.map(|id| self.read_project_config(name, id, cx));
        cx.notify();
    }

    fn read_project_config(
        &mut self,
        name: String,
        id: String,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Task<()> {
        let source = self.source.clone();
        let work = cx.background_spawn(async move { source.project_config(&id) });
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let config = work.await;
            this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                let Some(menu) = this.project_menu.as_mut().filter(|menu| menu.name == name) else {
                    return;
                };
                menu.config = match config {
                    Ok(config) => StoredConfig::Loaded(config),
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(SessionSidebarEvent::SignInEnded(ended));
                        StoredConfig::Failed
                    }
                    Err(_) => StoredConfig::Failed,
                };
                cx.notify();
            })
            .ok();
        })
    }

    /// Closes the project menu and gives focus back to its button.
    pub(super) fn close_project_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.project_menu.take() else {
            return;
        };
        self._project_config = None;
        if let Some(focus) = self.folder_actions_focus.get(&menu.name) {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn highlight_project_action(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.project_menu
            && menu.highlighted != Some(at)
        {
            menu.highlighted = Some(at);
            cx.notify();
        }
    }

    /// The project menu's keys, as the row menu takes them.
    fn project_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &self.project_menu else {
            return;
        };
        let actions = self
            .project_named(&menu.name)
            .map(|project| self.project_actions(project))
            .unwrap_or_default();
        let enabled: Vec<usize> = if Self::project_action_enabled(menu) {
            (0..actions.len()).collect()
        } else {
            Vec::new()
        };
        let (name, highlighted) = (menu.name.clone(), menu.highlighted);
        let place = highlighted.and_then(|at| enabled.iter().position(|enabled| *enabled == at));
        let next = match event.keystroke.key.as_str() {
            "down" => place.map_or(Some(0), |place| Some((place + 1) % enabled.len())),
            "up" => Some(place.map_or(enabled.len().wrapping_sub(1), |place| {
                place.checked_sub(1).unwrap_or(enabled.len() - 1)
            })),
            "home" => Some(0),
            "end" => Some(enabled.len().wrapping_sub(1)),
            "enter" | "space" => {
                if let Some(action) = highlighted.and_then(|at| actions.get(at)) {
                    self.pick_project_action(name, *action, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "escape" | "tab" => {
                self.close_project_menu(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(at) = next.and_then(|place| enabled.get(place)) {
            self.highlight_project_action(*at, cx);
        }
        cx.stop_propagation();
    }

    fn pick_project_action(
        &mut self,
        name: String,
        action: ProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(StoredConfig::Loaded(config)) = self
            .project_menu
            .as_ref()
            .filter(|menu| menu.name == name)
            .map(|menu| &menu.config)
        else {
            return;
        };
        let config = config.clone();
        self.close_project_menu(window, cx);
        let ProjectAction::Mute { muted } = action;
        self.set_project_muted(name, !muted, config, window, cx);
    }

    /// Mutes or unmutes the project `name` by storing `config` with `muted`
    /// set or removed. Nothing changes until the server answers: then the
    /// folder takes the project it saved, and every session filed in it
    /// follows; if it refuses, a toast says so (`Sidebar.tsx:7725-7743`).
    fn set_project_muted(
        &mut self,
        name: String,
        muted: bool,
        config: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.project_named(&name).map(|project| project.id.clone()) else {
            return;
        };
        let generation = match self.project_mutes.begin(&name, None) {
            Ok(generation) => generation,
            Err(StillSaving) => {
                window.push_notification(toast(shared(t!("sessions.still_saving"))), cx);
                return;
            }
        };
        let config = model::with_muted(config, muted);
        let source = self.source.clone();
        let work = cx.background_spawn({
            let name = name.clone();
            async move { source.save_project_config(id.as_deref(), &name, &config) }
        });
        let epoch = self.epoch;
        let task = cx.spawn_in(window, {
            let name = name.clone();
            async move |this, cx| {
                let saved = work.await;
                this.update_in(cx, |this, window, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    let summary = saved.as_ref().ok().map(|project| project.summary());
                    this.project_mutes
                        .settle(&name, generation, summary.clone());
                    match saved {
                        Ok(_) => {
                            if let (Some(summary), ListState::Loaded(first)) =
                                (summary, &mut this.state)
                            {
                                model::upsert_project(&mut first.projects, summary);
                            }
                            this.sync_folder_focus(cx);
                            this.end_project_grace_later(name.clone(), generation, cx);
                        }
                        Err(NotSaved { known, error }) => {
                            this.project_mutes.expire(&name, generation);
                            if let (Some(known), ListState::Loaded(first)) =
                                (known, &mut this.state)
                            {
                                model::upsert_project(&mut first.projects, known.summary());
                            }
                            let failed = if muted {
                                t!("sessions.mute_project_failed")
                            } else {
                                t!("sessions.unmute_project_failed")
                            };
                            window.push_notification(toast(shared(failed)), cx);
                            if let LoadError::Ended(ended) = error {
                                cx.emit(SessionSidebarEvent::SignInEnded(ended));
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        });
        self._project_saves.insert(name, task);
    }

    /// Lets folders read from the server show their own mute again once
    /// the project save's grace ends, and reads the list again if one said
    /// otherwise meanwhile, as a session's mute does (`sessionMute.ts:181-208`).
    fn end_project_grace_later(&mut self, name: String, generation: u64, cx: &mut Context<Self>) {
        let task = cx.spawn({
            let name = name.clone();
            async move |this, cx| {
                cx.background_executor().timer(mute::GRACE).await;
                this.update(cx, |this, cx| {
                    if this.project_mutes.expire(&name, generation) {
                        this.refresh(cx);
                    }
                })
                .ok();
            }
        });
        self._project_grace.insert(name, task);
    }

    /// A project folder's header: the folder glyph in the muted colour,
    /// then the name (`Sidebar.tsx:2190-2209`). A click opens or closes the
    /// folder; it takes the hover fill while the pointer is over it or its
    /// menu is open (`SIDEBAR_OPEN_MENU_HIGHLIGHT`).
    pub(super) fn folder_header(
        &self,
        project: &Project,
        open: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = project.name.clone();
        let menu = self
            .project_menu
            .as_ref()
            .filter(|menu| menu.name == name)
            .map(|menu| menu.highlighted);
        let keyboard = window.last_input_was_keyboard()
            && self
                .folder_actions_focus
                .get(&name)
                .is_some_and(|focus| focus.is_focused(window));
        let pointer = self.hovered_folder.as_deref() == Some(name.as_str());
        let shown = menu.is_some() || keyboard || pointer;
        let fill = menu::highlight(cx);
        let fg = cx.theme().foreground;
        let hovered = name.clone();
        let toggled = name.clone();
        div()
            .id(SharedString::from(format!("project-{name}")))
            .test_support()
            .role(Role::TreeItem)
            .aria_label(SharedString::from(name.clone()))
            .aria_expanded(open)
            .relative()
            .rounded(px(ROW_RADIUS))
            .hover(move |style| style.bg(fill))
            .when(menu.is_some(), |this| this.bg(fill))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let now = over.then(|| hovered.clone());
                if *over || this.hovered_folder.as_ref() == Some(&hovered) {
                    this.hovered_folder = now;
                    cx.notify();
                }
            }))
            .on_click(
                cx.listener(move |this, _, window, cx| this.toggle_folder(&toggled, window, cx)),
            )
            .child(
                row_frame(ROW_INSET, cx)
                    .text_color(fg)
                    .when(shown, |this| this.pe(px(FOLDER_BUTTONS_RESERVE), cx))
                    .child(icon_box(
                        if open {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        },
                        cx.theme().muted_foreground,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.clone()),
                    )
                    .when_muted(project.muted, cx),
            )
            .child(self.folder_buttons(project, shown, menu, window, cx))
    }

    /// The buttons after a folder's name: New session in project (decision
    /// O16-6), and the actions button that opens
    /// the project menu, when the menu has an item. They are always laid
    /// out, so Tab reaches the actions button, and show only when
    /// [`Self::folder_header`] says so.
    fn folder_buttons(
        &self,
        project: &Project,
        shown: bool,
        menu: Option<Option<usize>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let rtl = l10n::is_rtl(cx);
        let open = menu.is_some();
        let theme = cx.theme();
        let (muted, muted_fg, fg) = (theme.muted, theme.muted_foreground, theme.foreground);
        let hover = menu::highlight(cx);
        let name = project.name.clone();
        let new_session = Button::new(SharedString::from(format!("project-new-session-{name}")))
            .ghost()
            .size(px(ROW_BUTTON))
            .rounded(px(ROW_RADIUS))
            .icon(lucide("message-circle-plus").size(px(ROW_BUTTON_ICON)))
            .text_color(muted_fg)
            .accessibility_label(shared(t!("sessions.new_session_in", name = name)))
            .tooltip(shared(t!("sessions.new_session_in_project")))
            .on_click({
                let project = project.clone();
                cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(SessionSidebarEvent::NewSessionIn(project.clone()))
                })
            });
        let has_menu = !self.project_actions(project).is_empty();
        let trigger = has_menu.then(|| {
            let toggled = name.clone();
            let mut trigger = Button::new(SharedString::from(format!("project-actions-{name}")))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(transparent_black())
                        .foreground(if open { fg } else { muted_fg })
                        .hover(if open { transparent_black() } else { hover })
                        .active(transparent_black()),
                )
                .size(px(ROW_BUTTON - 2.))
                .rounded(px(ROW_RADIUS))
                .icon(Icon::new(IconName::Ellipsis).size(px(ROW_BUTTON_ICON)))
                .aria_expanded(open)
                .accessibility_label(shared(t!("sessions.project_actions", name = name)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_project_menu(toggled.clone(), window, cx);
                }));
            if let Some(focus) = self.folder_actions_focus.get(&name) {
                trigger = trigger.track_focus(focus);
            }
            div()
                .relative()
                .size(px(ROW_BUTTON))
                .child(
                    div()
                        .m(px(1.))
                        .size(px(ROW_BUTTON - 2.))
                        .rounded(px(ROW_RADIUS))
                        .when(open, |this| this.bg(muted))
                        .child(trigger),
                )
                .when_some(menu, |this, highlighted| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(ROW_BUTTON + menu::OFFSET))
                            .inset_e(px(0.), cx)
                            .size_0()
                            .child(
                                deferred(
                                    anchored()
                                        .anchor(if rtl {
                                            Anchor::TopLeft
                                        } else {
                                            Anchor::TopRight
                                        })
                                        .snap_to_window_with_margin(px(4.))
                                        .child(self.render_project_menu(
                                            project,
                                            highlighted,
                                            window,
                                            cx,
                                        )),
                                )
                                .with_priority(2),
                            ),
                    )
                })
        });
        l10n::row(cx)
            .id(SharedString::from(format!("project-buttons-{name}")))
            .absolute()
            .top(px((ROW_HEIGHT - ROW_BUTTON) / 2.))
            .inset_e(px(ROW_BUTTONS_INSET), cx)
            .items_center()
            .gap(px(ROW_BUTTON_GAP))
            .when(!shown, |this| this.opacity(0.))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(new_session)
            .children(trigger)
    }

    fn render_project_menu(
        &self,
        project: &Project,
        highlighted: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let enabled = self
            .project_menu
            .as_ref()
            .is_some_and(Self::project_action_enabled);
        let mut rhythm = menu::Rhythm::default();
        let mut surface = menu::surface("project-menu".into(), PROJECT_MENU_MIN_WIDTH, cx)
            .track_focus(&self.project_menu_focus)
            .on_key_down(cx.listener(Self::project_menu_key));
        for (at, action) in self.project_actions(project).into_iter().enumerate() {
            let height = rhythm.next(menu::ROW_HEIGHT, window);
            surface = surface.child(self.project_menu_item(
                &project.name,
                at,
                action,
                enabled,
                highlighted == Some(at),
                height,
                cx,
            ));
        }
        surface
    }

    #[allow(clippy::too_many_arguments)]
    fn project_menu_item(
        &self,
        name: &str,
        at: usize,
        action: ProjectAction,
        enabled: bool,
        highlighted: bool,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let ProjectAction::Mute { muted } = action;
        let (icon, label) = if muted {
            (Icon::new(IconName::Bell), t!("sessions.unmute_project"))
        } else {
            (lucide("bell-off"), t!("sessions.mute_project"))
        };
        let label = shared(label);
        let fill = menu::highlight(cx);
        let name = name.to_owned();
        l10n::row(cx)
            .id("project-menu-mute")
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
                icon.size(px(ROW_BUTTON_ICON))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground),
            )
            .child(label)
            .when(enabled, |this| {
                this.aria_selected(highlighted)
                    .when(highlighted, |this| this.bg(fill))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.highlight_project_action(at, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_project_action(name.clone(), action, window, cx);
                    }))
            })
            .when(!enabled, |this| this.opacity(0.5))
            .a11y_disabled(!enabled)
    }
}
