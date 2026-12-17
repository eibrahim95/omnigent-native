//! Managed sandboxes in New session: the Cloud rows of the host menu, the
//! repository chip that stands in for the folder chip while a sandbox is
//! chosen, and its popover (`NewChatDialog.tsx:7200-7300`, `:7960-8040`;
//! `SandboxRepositoryPicker.tsx`).

use gpui_kit::base::{LogicalStyledExt as _, Selectable as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
    transparent_black,
};
use rust_i18n::t;

use super::super::launch::{Launch, SandboxStart};
use super::super::sandbox::{self, Repo};
use super::super::store;
use super::{
    Menu, NewSessionPage, STRIP_ITEM, STRIP_LINE, STRIP_TEXT, TEXT, WORKSPACE_MENU_OFFSET, below,
    menu_heading, menu_row,
};
use crate::composer::model::new_stable_id;
use crate::l10n;
use crate::menu;
use crate::sessions::lucide;
use crate::shared;

/// The repository popover (`w-96 p-3`).
const REPO_MENU_WIDTH: f32 = 384.;
const REPO_MENU_PADDING: f32 = 12.;
/// A field of the popover (`px-3 py-2 text-sm`).
const FIELD: f32 = 36.;
/// The branch field (`sm:w-40`).
const BRANCH_WIDTH: f32 = 160.;

/// A repository in the popover, with its own branch field.
pub(super) struct RepoRow {
    url: String,
    branch: Entity<InputState>,
    _changed: Subscription,
}

impl NewSessionPage {
    /// The sandbox rows the server offers, one per provider.
    pub(super) fn sandbox_offers(&self) -> Vec<Option<String>> {
        sandbox::offers(self.info.as_ref())
    }

    /// The chosen sandbox's row name, while one is chosen.
    pub(super) fn sandbox_label(&self) -> Option<String> {
        self.sandbox
            .as_ref()
            .map(|provider| sandbox::label(provider.as_deref()))
    }

    fn max_repos(&self) -> usize {
        let provider = self.sandbox.clone().flatten();
        sandbox::max_repos(self.info.as_ref(), provider.as_deref())
    }

    /// The repositories as the popover holds them.
    pub(super) fn repos(&self, cx: &App) -> Vec<Repo> {
        self.repos
            .iter()
            .map(|row| Repo {
                url: row.url.clone(),
                branch: row.branch.read(cx).value().to_string(),
            })
            .collect()
    }

    /// Chooses the sandbox of `provider` in place of a host; New session
    /// opens on it next time, as the official sticky choice does.
    pub(super) fn pick_sandbox(&mut self, provider: Option<String>, cx: &mut Context<Self>) {
        let key = sandbox::remembered(provider.as_deref());
        self.remember(cx, {
            let key = key.clone();
            move |db, server| store::set_last_host(db, server, &key)
        });
        self.remembered.host = Some(key);
        self.sandbox = Some(provider);
        self.menu = None;
        cx.notify();
    }

    /// Takes the sandbox New session was left on, once the server offers
    /// it; a sandbox it no longer offers gives way to the hosts.
    pub(super) fn seed_sandbox(&mut self, cx: &mut Context<Self>) {
        let offers = self.sandbox_offers();
        if let Some(chosen) = &self.sandbox {
            if !offers.contains(chosen) {
                self.sandbox = None;
                cx.notify();
            }
            return;
        }
        let remembered = self
            .remembered
            .host
            .as_deref()
            .and_then(sandbox::from_remembered);
        if let Some(provider) = remembered.filter(|provider| offers.contains(provider)) {
            self.sandbox = Some(provider);
            cx.notify();
        }
    }

    /// The repository field's text changed or was entered.
    pub(super) fn repo_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.repo_typed = input.read(cx).value().to_string();
                cx.notify();
            }
            InputEvent::PressEnter { .. } => self.add_typed_repo(window, cx),
            _ => {}
        }
    }

    /// Adds the typed URL to the repositories, when it can be added.
    fn add_typed_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.repo_typed.trim().to_owned();
        let repos = self.repos(cx);
        if typed.is_empty()
            || sandbox::url_problem(&typed, &repos).is_some()
            || repos.len() >= self.max_repos()
        {
            return;
        }
        self.push_repo(
            Repo {
                url: typed,
                branch: String::new(),
            },
            window,
            cx,
        );
        self.repo_typed.clear();
        self.repo_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn push_repo(&mut self, repo: Repo, window: &mut Window, cx: &mut Context<Self>) {
        let branch = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder(shared(t!("new_session.sandbox.branch_placeholder")));
            state.set_value(repo.branch.clone(), window, cx);
            state
        });
        let changed = cx.subscribe(&branch, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.repos.push(RepoRow {
            url: repo.url,
            branch,
            _changed: changed,
        });
    }

    fn remove_repo(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.repos.len() {
            self.repos.remove(at);
        }
        cx.notify();
    }

    /// Puts back the repositories a start was made with.
    pub(super) fn set_repos(
        &mut self,
        repos: Vec<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.repos.clear();
        for repo in repos {
            self.push_repo(repo, window, cx);
        }
        self.repo_typed.clear();
        self.repo_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Why Start would not start on the chosen sandbox, as a strings key.
    pub(super) fn sandbox_block(&self, cx: &App) -> Option<String> {
        let max = self.max_repos();
        sandbox::blocker(&self.repos(cx), &self.repo_typed, max).map(|key| {
            if key == "new_session.sandbox.blocked_too_many" {
                t!(key, count = max).to_string()
            } else {
                t!(key).to_string()
            }
        })
    }

    /// What Start hands the shell for the chosen sandbox.
    pub(super) fn sandbox_launch(&self, launch: Launch, cx: &App) -> Launch {
        let info = self.info.clone().unwrap_or_default();
        launch.on_sandbox(SandboxStart {
            provider: self.sandbox.clone().flatten(),
            repos: self.repos(cx),
            durable: info.durable_initial_input,
            host_id: info.request_managed_sandbox_host_id.then(new_stable_id),
        })
    }

    /// The host menu's Cloud group: a heading and a row per sandbox the
    /// server offers, pinned above the hosts.
    pub(super) fn render_sandbox_rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offers = self.sandbox_offers();
        if offers.is_empty() {
            return None;
        }
        let muted_fg = cx.theme().muted_foreground;
        let hover = menu::highlight(cx);
        let rows: Vec<AnyElement> = offers
            .into_iter()
            .map(|provider| {
                let selected = self.sandbox.as_ref() == Some(&provider);
                let label = sandbox::label(provider.as_deref());
                let id = format!(
                    "new-session-sandbox-{}",
                    provider.as_deref().unwrap_or("default")
                );
                menu_row!(id, cx)
                    .aria_label(shared(label.clone()))
                    .aria_selected(selected)
                    .when(selected, |row| row.bg(hover))
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.pick_sandbox(provider.clone(), cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .size(px(16.))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .child(lucide("monitor-cloud").size(px(14.)).text_color(muted_fg)),
                    )
                    .child(div().truncate().child(label))
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .child(menu_heading(
                    t!("new_session.sandbox.cloud").to_string(),
                    cx,
                ))
                .children(rows)
                .child(menu::separator(4., 4., cx))
                .into_any_element(),
        )
    }

    /// The repository chip (`new-chat-landing-repo-chip`), the sandbox's
    /// stand-in for the folder chip: there is no folder to browse before
    /// the sandbox exists, so it names the repositories to clone.
    pub(super) fn render_repo_chip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let open = self.menu == Some(Menu::Repo);
        let repos = self.repos(cx);
        let label = sandbox::chip_label(&repos);
        let described = if repos.is_empty() {
            t!("new_session.sandbox.none_selected").to_string()
        } else {
            label.clone()
        };
        let chip = Button::new("new-session-repo")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(muted_fg)
                    .hover(theme.muted)
                    .active(theme.muted),
            )
            .accessibility_label(shared(t!(
                "new_session.sandbox.chip_label",
                repos = described
            )))
            .aria_expanded(open)
            .selected(open)
            .h(px(STRIP_ITEM))
            .min_w_0()
            .px(px(4.))
            .rounded(px(6.))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .text_size(px(STRIP_TEXT))
                    .line_height(px(STRIP_LINE))
                    .text_color(muted_fg)
                    .child(
                        lucide("git-branch")
                            .size(px(14.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    )
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.))
                            .text_color(muted_fg)
                            .flex_shrink_0(),
                    ),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Repo, cx)));
        let popover = open.then(|| self.render_repo_menu(window, cx));
        div()
            .relative()
            .min_w_0()
            .child(chip)
            .children(popover)
            .into_any_element()
    }

    fn render_repo_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted_fg, fg, danger, border) = (
            theme.muted_foreground,
            theme.foreground,
            theme.danger,
            theme.border,
        );
        let max = self.max_repos();
        let repos = self.repos(cx);
        let rows: Vec<AnyElement> = self
            .repos
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let repo = Repo {
                    url: row.url.clone(),
                    branch: row.branch.read(cx).value().to_string(),
                };
                let name = repo.name();
                let invalid = !sandbox::valid_branch(&repo.branch);
                l10n::row(cx)
                    .id(ElementId::Name(SharedString::from(format!(
                        "new-session-repo-row-{at}"
                    ))))
                    .test_support()
                    .role(Role::Group)
                    .aria_label(shared(name.clone()))
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(TEXT))
                            .text_color(fg)
                            .child(name.clone()),
                    )
                    .child(
                        div().w(px(BRANCH_WIDTH)).flex_shrink_0().child(
                            Input::new(&row.branch)
                                .id(ElementId::Name(SharedString::from(format!(
                                    "new-session-repo-branch-{at}"
                                ))))
                                .aria_label(shared(t!(
                                    "new_session.sandbox.branch_label",
                                    name = name.clone()
                                )))
                                .small()
                                .when(invalid, |input| input.border_color(danger)),
                        ),
                    )
                    .child(
                        Button::new(ElementId::Name(SharedString::from(format!(
                            "new-session-repo-remove-{at}"
                        ))))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::Close).text_color(muted_fg))
                        .accessibility_label(shared(t!("new_session.sandbox.remove", name = name)))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_repo(at, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        let branch_note = repos
            .iter()
            .any(|repo| !sandbox::valid_branch(&repo.branch))
            .then(|| t!("new_session.sandbox.invalid_branch").to_string());
        let can_add_more = repos.len() < max;
        let typed = !self.repo_typed.trim().is_empty();
        let problem = sandbox::url_problem(&self.repo_typed, &repos).map(|key| t!(key).to_string());
        let can_add = typed && problem.is_none() && can_add_more;
        let adder = (can_add_more || typed).then(|| {
            v_flex()
                .gap(px(6.))
                .when(!repos.is_empty(), |column| {
                    column.child(div().my(px(2.)).h(px(1.)).bg(border))
                })
                .child(
                    l10n::row(cx)
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.repo_input)
                                    .id("new-session-repo-url")
                                    .aria_label(shared(t!("new_session.sandbox.url_label")))
                                    .h(px(FIELD))
                                    .text_size(px(TEXT))
                                    .when(problem.is_some(), |input| input.border_color(danger)),
                            ),
                        )
                        .child(
                            Button::new("new-session-repo-add")
                                .outline()
                                .h(px(FIELD))
                                .icon(Icon::new(IconName::Plus))
                                .label(shared(t!("new_session.sandbox.add")))
                                .disabled(!can_add)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_typed_repo(window, cx)
                                })),
                        ),
                )
                .children(problem.map(|problem| {
                    div()
                        .id("new-session-repo-url-problem")
                        .w_full()
                        .whitespace_normal()
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(shared(problem.clone()))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(danger)
                        .text_start(cx)
                        .child(problem)
                }))
        });
        let help = if max > 1 {
            t!("new_session.sandbox.help_many")
        } else {
            t!("new_session.sandbox.help_one")
        };
        let surface = menu::surface("new-session-repo-menu".into(), REPO_MENU_WIDTH, cx)
            .w(px(REPO_MENU_WIDTH))
            .p(px(REPO_MENU_PADDING))
            .gap(px(8.))
            .aria_label(shared(t!("new_session.sandbox.heading")))
            .child(
                div()
                    .text_size(px(TEXT))
                    .line_height(px(20.))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(fg)
                    .text_start(cx)
                    .child(shared(t!("new_session.sandbox.heading"))),
            )
            .children(rows)
            .children(branch_note.map(|note| {
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(danger)
                    .text_start(cx)
                    .child(note)
            }))
            .children(adder)
            .child(
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(TEXT))
                    .line_height(px(20.))
                    .text_color(muted_fg)
                    .text_start(cx)
                    .child(shared(help)),
            );
        below(
            "new-session-repo-backdrop",
            surface.into_any_element(),
            STRIP_ITEM + WORKSPACE_MENU_OFFSET,
            false,
            window,
            cx,
        )
    }
}
