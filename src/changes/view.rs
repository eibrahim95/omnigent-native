//! The right panel's Changes tab: the session's changed files, and one
//! file's line diff or summary (`FilesPanel.tsx`, `FlatFileList.tsx`,
//! `FileViewer.tsx` at v0.24.0; the prototype's `rc-s01`).

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffState},
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use std::rc::Rc;

use super::model::{
    ChangedFile, CommitsLoad, ListLoad, Review, Section, Sort, Status, format_bytes, groups,
};
use super::workspace::{self, Commit, Scope, Support};
use crate::l10n;
use crate::right_panel::OnClick;
use crate::sessions::lucide;
use crate::shared;
use crate::theme::AppColors;

const HEADER_HEIGHT: f32 = 44.;
const TEXT: f32 = 14.;
const SMALL: f32 = 12.;
const TINY: f32 = 10.;
const LINE: f32 = 20.;
const CELL: f32 = 24.;
const ROW_HEIGHT: f32 = 26.;
const STAT_WIDTH: f32 = 56.;
const BADGE_WIDTH: f32 = 22.;
const SIZE_WIDTH: f32 = 56.;

/// What the Changes list shows.
pub struct List<'a> {
    /// The last list the server gave, kept through a failed read.
    pub files: Option<&'a [ChangedFile]>,
    pub load: &'a ListLoad,
    /// Whether the workspace is a Git repository, once known.
    pub git: Option<bool>,
    pub query: &'a str,
    pub show_hidden: bool,
    /// The files shown, in the list's order, and how many it hides.
    pub visible: Vec<&'a ChangedFile>,
    pub hidden: usize,
    pub sort: Sort,
    pub search: &'a Entity<InputState>,
    pub compare: Compare<'a>,
    /// The repositories whose group is folded.
    pub collapsed: &'a std::collections::HashSet<String>,
}

/// What the list compares, and what else it could.
pub struct Compare<'a> {
    pub support: Support,
    pub scope: &'a Scope,
    pub section: Section,
    pub commits: &'a CommitsLoad,
    /// The branch the branch point is on, once known.
    pub reference: Option<&'a str>,
    /// The panel is too narrow for the section names.
    pub narrow: bool,
    /// Now, in seconds since the epoch.
    pub now: i64,
}

/// What choosing a comparison does.
pub type OnScope = Rc<dyn Fn(Scope, &mut Window, &mut App)>;
/// What choosing a section does.
pub type OnSection = Rc<dyn Fn(Section, &mut Window, &mut App)>;

/// What the comparison controls do.
pub struct CompareActions {
    pub choose: OnScope,
    pub section: OnSection,
    pub retry_commits: OnClick,
}

/// What choosing a sort does.
pub type OnSort = Rc<dyn Fn(Sort, &mut Window, &mut App)>;

/// What the list's controls do.
pub struct ListActions<'a> {
    pub open: &'a dyn Fn(&str) -> OnClick,
    /// Folds or unfolds a repository's group.
    pub toggle_group: &'a dyn Fn(&str) -> OnClick,
    pub refresh: OnClick,
    pub retry: OnClick,
    pub hidden: OnClick,
    pub show: OnClick,
    pub sort: OnSort,
    pub compare: CompareActions,
}

/// One file's review.
pub enum Shown<'a> {
    Loading,
    Failed(String),
    Review(&'a Review, Option<&'a Entity<DiffState>>),
}

/// What the file view shows.
pub struct FileView<'a> {
    pub file: &'a ChangedFile,
    /// Its place among the files listed, from 1, and how many there are.
    pub index: usize,
    pub count: usize,
    pub shown: Shown<'a>,
}

/// What the file view's controls do.
pub struct FileActions {
    pub previous: Option<OnClick>,
    pub next: Option<OnClick>,
}

fn header(
    offline: bool,
    compare: &Compare,
    actions: &CompareActions,
    refresh: OnClick,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let asleep = offline.then(|| {
        l10n::row(cx)
            .id("changes-asleep")
            .test_support()
            .aria_label(shared(t!("changes.asleep_badge")))
            .items_center()
            .gap(px(3.))
            .px(px(5.))
            .h(px(16.))
            .rounded(px(4.))
            .bg(theme.muted)
            .text_size(px(TINY))
            .text_color(muted)
            .child(Icon::new(IconName::Moon).size(px(10.)))
            .child(t!("changes.asleep_badge").to_string())
    });
    let leading: Vec<AnyElement> = match compare.scope {
        Scope::Commit(commit) if compare.section == Section::Changes => {
            commit_heading(commit, compare.now, actions.section.clone(), cx)
        }
        scope if compare.narrow && compare.support.any() => {
            vec![scope_control(scope, compare, actions.choose.clone(), cx)]
        }
        scope => vec![
            div()
                .id("changes-heading")
                .test_support()
                .role(Role::Heading)
                .ps(px(4.), cx)
                .text_size(px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(shared(t!("changes.title")))
                .into_any_element(),
            scope_control(scope, compare, actions.choose.clone(), cx),
        ],
    };
    let sections = compare.support.commits.then(|| {
        let current = compare.section;
        let tab = |id: &'static str, section: Section, icon: &'static str, text: String| {
            let choose = actions.section.clone();
            let button = Button::new(id)
                .ghost()
                .xsmall()
                .selected(current == section)
                .icon(lucide(icon).size(px(13.)).text_color(muted))
                .accessibility_label(shared(text.clone()))
                .on_click(move |_, window, cx| choose(section, window, cx));
            if compare.narrow {
                button.tooltip(shared(text))
            } else {
                button.label(shared(text))
            }
        };
        l10n::row(cx)
            .id("changes-sections")
            .test_support()
            .role(Role::TabList)
            .aria_label(shared(t!("changes.sections")))
            .items_center()
            .gap(px(2.))
            .child(tab(
                "changes-tab-commits",
                Section::Commits,
                "git-commit-horizontal",
                t!("changes.tab_commits").to_string(),
            ))
            .child(tab(
                "changes-tab-changes",
                Section::Changes,
                "file-diff",
                t!("changes.tab_changes").to_string(),
            ))
    });
    l10n::row(cx)
        .w_full()
        .flex_shrink_0()
        .h(px(HEADER_HEIGHT))
        .px_2()
        .gap(px(6.))
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .children(leading)
        .children(asleep)
        .child(div().flex_1())
        .children(sections)
        .child(
            Button::new("changes-refresh")
                .ghost()
                .xsmall()
                .w(px(CELL))
                .h(px(CELL))
                .icon(
                    Icon::new(IconName::RefreshCw)
                        .size(px(14.))
                        .text_color(muted),
                )
                .tooltip(shared(t!("changes.refresh")))
                .accessibility_label(shared(t!("changes.refresh")))
                .on_click(refresh),
        )
        .into_any_element()
}

fn scope_name(scope: &Scope) -> String {
    match scope {
        Scope::Uncommitted => t!("changes.uncommitted").to_string(),
        Scope::BranchPoint => t!("changes.scope_branch").to_string(),
        Scope::Commit(commit) => t!("changes.scope_commit", sha = commit.short()).to_string(),
    }
}

/// What the list compares: plain words, or, when the host can compare
/// more, the comparison picker (`ChangesReviewComparison.tsx:61-170`).
fn scope_control(scope: &Scope, compare: &Compare, choose: OnScope, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    if !compare.support.branch_point {
        return div()
            .id("changes-scope")
            .test_support()
            .aria_label(shared(scope_name(scope)))
            .text_size(px(SMALL))
            .text_color(muted)
            .child(shared(scope_name(scope)))
            .into_any_element();
    }
    let reference = compare
        .reference
        .map(str::to_owned)
        .unwrap_or_else(|| t!("changes.default_branch").to_string());
    let current = scope.clone();
    Button::new("changes-scope")
        .ghost()
        .xsmall()
        .label(shared(scope_name(scope)))
        .dropdown_caret(true)
        .tooltip(shared(t!("changes.scope_label")))
        .accessibility_label(shared(scope_name(scope)))
        .text_color(muted)
        .dropdown_menu(move |menu, _, _| {
            let choices = [
                (
                    Scope::Uncommitted,
                    t!("changes.scope_uncommitted_hint").to_string(),
                ),
                (
                    Scope::BranchPoint,
                    t!("changes.scope_branch_hint", reference = reference).to_string(),
                ),
            ];
            choices.into_iter().fold(menu, |menu, (scope, hint)| {
                let choose = choose.clone();
                let checked = current == scope;
                let name = scope_name(&scope);
                let (title, line) = (shared(name.clone()), shared(hint.clone()));
                menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        v_flex()
                            .child(div().text_size(px(SMALL)).child(title.clone()))
                            .child(
                                div()
                                    .text_size(px(TINY))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(line.clone()),
                            )
                    })
                    .accessibility_label(shared(format!("{name}, {hint}")))
                    .checked(checked)
                    .on_click(move |_, window, cx| choose(scope.clone(), window, cx)),
                )
            })
        })
        .into_any_element()
}

/// The open commit's toolbar start: back to the list, then the commit
/// (`ChangesReviewCommit.tsx:117-238`).
fn commit_heading(commit: &Commit, now: i64, section: OnSection, cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    vec![
        Button::new("changes-back-to-commits")
            .ghost()
            .xsmall()
            .icon(Icon::new(l10n::back_icon(cx)).size(px(14.)))
            .label(shared(t!("changes.back_to_commits")))
            .on_click(move |_, window, cx| section(Section::Commits, window, cx))
            .into_any_element(),
        v_flex()
            .id("changes-commit-heading")
            .test_support()
            .role(Role::Heading)
            .aria_label(shared(commit.title().to_owned()))
            .min_w_0()
            .flex_shrink(1.)
            .child(
                div()
                    .truncate()
                    .text_size(px(SMALL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(shared(commit.title().to_owned())),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(TINY))
                    .text_color(theme.muted_foreground)
                    .child(shared(commit_meta(commit, now))),
            )
            .into_any_element(),
    ]
}

/// A commit's second line: author, short name and age.
fn commit_meta(commit: &Commit, now: i64) -> String {
    let mut parts = vec![commit.short().to_owned()];
    if !commit.author.is_empty() {
        parts.push(commit.author.clone());
    }
    if let Some(time) = commit.time {
        parts.push(workspace::ago(time, now));
    }
    parts.join(" · ")
}

fn sort_name(sort: Sort) -> String {
    match sort {
        Sort::Filename => t!("changes.sort_filename"),
        Sort::LastEdited => t!("changes.sort_last_edited"),
        Sort::Size => t!("changes.sort_size"),
        Sort::Type => t!("changes.sort_type"),
    }
    .to_string()
}

fn sort_icon(sort: Sort) -> Icon {
    match sort {
        Sort::Filename => lucide("arrow-down-a-z"),
        Sort::LastEdited => lucide("file-clock"),
        Sort::Size => lucide("arrow-down-wide-narrow"),
        Sort::Type => lucide("file-type"),
    }
}

fn toolbar(list: &List, hidden: OnClick, choose: OnSort, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let muted = theme.muted_foreground;
    let hidden_label = if list.show_hidden {
        t!("changes.hide_hidden")
    } else {
        t!("changes.show_hidden")
    };
    let hidden_tip = match list.hidden {
        0 => hidden_label.to_string(),
        1 => t!("changes.hidden_tip_one").to_string(),
        count => t!("changes.hidden_tip_other", count = count).to_string(),
    };
    let hidden_tint = if list.hidden > 0 {
        theme.warning
    } else {
        muted
    };
    let current = list.sort;
    l10n::row(cx)
        .w_full()
        .flex_shrink_0()
        .px_2()
        .py(px(6.))
        .gap_2()
        .items_center()
        .child(
            l10n::row(cx)
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .items_center()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .bg(colors.settings_button)
                .ps(px(10.), cx)
                .child(
                    Input::new(list.search)
                        .id("changes-search")
                        .aria_label(shared(t!("changes.search_label")))
                        .prefix(Icon::new(IconName::Search).size(px(14.)).text_color(muted))
                        .appearance(false)
                        .small()
                        .text_size(px(SMALL))
                        .flex_1()
                        .p_0(),
                ),
        )
        .child(
            Button::new("changes-sort")
                .ghost()
                .small()
                .icon(lucide("arrow-down-up").size(px(14.)).text_color(muted))
                .label(shared(sort_name(current)))
                .tooltip(shared(t!("changes.sort_files")))
                .accessibility_label(shared(t!("changes.sort_label", sort = sort_name(current))))
                .dropdown_menu(move |menu, _, _| {
                    Sort::ALL.iter().fold(menu, |menu, &sort| {
                        let choose = choose.clone();
                        menu.item(
                            PopupMenuItem::new(shared(sort_name(sort)))
                                .icon(sort_icon(sort))
                                .checked(sort == current)
                                .on_click(move |_, window, cx| choose(sort, window, cx)),
                        )
                    })
                }),
        )
        .child(
            Button::new("changes-hidden")
                .ghost()
                .xsmall()
                .selected(list.show_hidden)
                .w(px(CELL))
                .h(px(CELL))
                .icon(
                    Icon::new(if list.show_hidden {
                        IconName::Eye
                    } else {
                        IconName::EyeOff
                    })
                    .size(px(14.))
                    .text_color(hidden_tint),
                )
                .tooltip(shared(hidden_tip))
                .accessibility_label(shared(hidden_label))
                .on_click(hidden),
        )
        .into_any_element()
}

fn note(id: &'static str, text: String, top: f32, cx: &App) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(shared(text.clone()))
        .w_full()
        .px(px(16.))
        .py(px(4.))
        .text_size(px(SMALL))
        .line_height(px(16.))
        .pt(px(top))
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

/// The Changes tab with its list: the header, the search toolbar, then the
/// files or the state that stands for them.
pub fn list(list: List, actions: ListActions, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let offline = *list.load == ListLoad::Offline;
    let query = list.query.trim();
    let mut notes: Vec<AnyElement> = Vec::new();
    match list.load {
        ListLoad::Offline => notes.push(
            v_flex()
                .id("changes-offline")
                .test_support()
                .role(Role::Status)
                .aria_label(shared(format!(
                    "{} {}",
                    t!("changes.asleep_title"),
                    t!("changes.asleep_body")
                )))
                .w_full()
                .px(px(16.))
                .py(px(6.))
                .gap(px(2.))
                .child(
                    l10n::row(cx)
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(SMALL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(lucide("circle-pause").size(px(14.)))
                        .child(t!("changes.asleep_title").to_string()),
                )
                .child(
                    div()
                        .ps(px(20.), cx)
                        .text_size(px(SMALL))
                        .text_color(theme.muted_foreground)
                        .child(t!("changes.asleep_body").to_string()),
                )
                .into_any_element(),
        ),
        ListLoad::Failed(_) => notes.push(
            v_flex()
                .id("changes-failed")
                .test_support()
                .role(Role::Alert)
                .aria_label(shared(format!(
                    "{} {}",
                    t!("changes.failed_title"),
                    t!("changes.failed_body")
                )))
                .w_full()
                .px(px(16.))
                .when(list.files.is_none(), |note| note.flex_1().justify_center())
                .py(px(12.))
                .gap(px(4.))
                .items_center()
                .child(
                    div()
                        .text_size(px(TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(t!("changes.failed_title").to_string()),
                )
                .child(
                    div()
                        .text_size(px(SMALL))
                        .text_color(theme.muted_foreground)
                        .child(t!("changes.failed_body").to_string()),
                )
                .child(
                    Button::new("changes-retry")
                        .outline()
                        .small()
                        .mt(px(6.))
                        .label(shared(t!("changes.try_again")))
                        .on_click(actions.retry),
                )
                .into_any_element(),
        ),
        ListLoad::Unavailable(message) => {
            let title = match list.compare.scope {
                Scope::Commit(_) => t!("changes.commit_unavailable_title"),
                _ => t!("changes.comparison_unavailable"),
            };
            notes.push(trouble(
                "changes-scope-unavailable",
                title.to_string(),
                message.clone(),
                actions.retry,
                cx,
            ))
        }
        ListLoad::Loading | ListLoad::Loaded => {}
    }
    let visible = &list.visible;
    let hidden_count = list.hidden;
    let body = match list.files {
        None if *list.load == ListLoad::Loading => Some(note(
            "changes-loading",
            match list.compare.scope {
                Scope::Uncommitted => t!("changes.loading"),
                Scope::BranchPoint => t!("changes.comparing_branch"),
                Scope::Commit(_) => t!("changes.comparing"),
            }
            .to_string(),
            4.,
            cx,
        )),
        None => None,
        Some([]) => Some(note(
            "changes-empty",
            match list.compare.scope {
                Scope::Uncommitted => t!("changes.empty").to_string(),
                Scope::BranchPoint => t!(
                    "changes.branch_clean",
                    reference = list
                        .compare
                        .reference
                        .map(str::to_owned)
                        .unwrap_or_else(|| t!("changes.default_branch").to_string())
                )
                .to_string(),
                Scope::Commit(_) => t!("changes.commit_clean").to_string(),
            },
            8.,
            cx,
        )),
        Some(_) if visible.is_empty() && hidden_count > 0 && query.is_empty() => Some(
            l10n::row(cx)
                .id("changes-all-hidden")
                .test_support()
                .role(Role::Status)
                .px(px(16.))
                .pt(px(8.))
                .gap_1()
                .text_size(px(SMALL))
                .text_color(theme.muted_foreground)
                .child(t!("changes.all_hidden").to_string())
                .child(show_link(actions.show, cx))
                .into_any_element(),
        ),
        Some(_) if visible.is_empty() => Some(note(
            "changes-no-match",
            t!("changes.no_match", query = query).to_string(),
            8.,
            cx,
        )),
        Some(_) => {
            let hidden_line = (hidden_count > 0).then(|| {
                l10n::row(cx)
                    .id("changes-some-hidden")
                    .test_support()
                    .px(px(16.))
                    .py(px(2.))
                    .gap_1()
                    .text_size(px(SMALL))
                    .text_color(theme.muted_foreground)
                    .child(if hidden_count == 1 {
                        t!("changes.some_hidden_one").to_string()
                    } else {
                        t!("changes.some_hidden_other", count = hidden_count).to_string()
                    })
                    .child(show_link(actions.show, cx))
            });
            Some(
                v_flex()
                    .id("changes-list")
                    .test_support()
                    .role(Role::List)
                    .aria_label(shared(t!("changes.title")))
                    .w_full()
                    .px(px(6.))
                    .gap(px(2.))
                    .children(hidden_line)
                    .children(match groups(visible) {
                        Some(groups) => groups
                            .into_iter()
                            .map(|(root, files)| {
                                let folded = list.collapsed.contains(&root);
                                group(
                                    &root,
                                    &files,
                                    folded,
                                    (actions.toggle_group)(&root),
                                    actions.open,
                                    cx,
                                )
                            })
                            .collect::<Vec<_>>(),
                        None => visible
                            .iter()
                            .map(|file| row(file, (actions.open)(&file.path), cx))
                            .collect(),
                    })
                    .into_any_element(),
            )
        }
    };
    let coverage = (list.git == Some(false) && *list.compare.scope == Scope::Uncommitted)
        .then(|| note("changes-not-git", t!("changes.not_git").to_string(), 4., cx));
    let header = header(
        offline,
        &list.compare,
        &actions.compare,
        actions.refresh,
        cx,
    );
    if list.compare.section == Section::Commits {
        return l10n::align_start(v_flex(), cx)
            .id("changes-panel")
            .test_support()
            .role(Role::Region)
            .aria_label(shared(t!("changes.title")))
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(colors.card)
            .child(header)
            .child(
                v_flex()
                    .id("changes-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .pb_2()
                    .child(commits(&list.compare, actions.compare, cx)),
            )
            .into_any_element();
    }
    l10n::align_start(v_flex(), cx)
        .id("changes-panel")
        .test_support()
        .role(Role::Region)
        .aria_label(shared(t!("changes.title")))
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .bg(colors.card)
        .child(header)
        .child(toolbar(&list, actions.hidden, actions.sort.clone(), cx))
        .child(
            v_flex()
                .id("changes-scroll")
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .pb_2()
                .children(notes)
                .children(body)
                .children(coverage),
        )
        .into_any_element()
}

/// A problem that stands for the list: a title, the reason, and Try Again.
fn trouble(
    id: &'static str,
    title: String,
    message: String,
    retry: OnClick,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Alert)
        .aria_label(shared(format!("{title} {message}")))
        .w_full()
        .px(px(16.))
        .py(px(12.))
        .gap(px(4.))
        .items_center()
        .child(
            div()
                .text_size(px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(title),
        )
        .child(
            div()
                .text_size(px(SMALL))
                .text_color(theme.muted_foreground)
                .child(message),
        )
        .child(
            Button::new(SharedString::from(format!("{id}-retry")))
                .outline()
                .small()
                .mt(px(6.))
                .label(shared(t!("changes.try_again")))
                .on_click(retry),
        )
        .into_any_element()
}

/// The branch's commits since it left the default branch, newest first
/// (`BranchCommitList`, `ChangesReviewCommits.tsx:74-159`).
fn commits(compare: &Compare, actions: CompareActions, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let listed = match compare.commits {
        CommitsLoad::Idle | CommitsLoad::Loading => {
            return note(
                "changes-commits-loading",
                t!("changes.commits_loading").to_string(),
                8.,
                cx,
            );
        }
        CommitsLoad::Unavailable(message) => {
            return v_flex()
                .w_full()
                .items_center()
                .child(note("changes-commits-unavailable", message.clone(), 8., cx))
                .child(
                    Button::new("changes-commits-retry")
                        .outline()
                        .small()
                        .mt(px(6.))
                        .label(shared(t!("changes.try_again")))
                        .on_click(actions.retry_commits),
                )
                .into_any_element();
        }
        CommitsLoad::Listed(listed) => listed,
    };
    let reference = if listed.base.reference.is_empty() {
        t!("changes.default_branch").to_string()
    } else {
        listed.base.reference.clone()
    };
    if listed.commits.is_empty() {
        return note(
            "changes-commits-empty",
            t!("changes.commits_empty", reference = reference).to_string(),
            8.,
            cx,
        );
    }
    let shown = match compare.scope {
        Scope::Commit(commit) => Some(commit.object.as_str()),
        _ => None,
    };
    let rows = listed.commits.iter().map(|commit| {
        let choose = actions.choose.clone();
        let chosen = commit.clone();
        let current = shown == Some(commit.object.as_str());
        l10n::row(cx)
            .id(SharedString::from(format!(
                "changes-commit-{}",
                commit.object
            )))
            .test_support()
            .role(Role::Button)
            .aria_label(shared(format!(
                "{}, {}",
                commit.title(),
                commit_meta(commit, compare.now)
            )))
            .w_full()
            .px(px(8.))
            .py(px(4.))
            .gap(px(6.))
            .items_start()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|row| row.bg(theme.muted))
            .when(current, |row| row.bg(theme.muted))
            .on_click(move |_, window, cx| choose(Scope::Commit(chosen.clone()), window, cx))
            .child(
                div()
                    .w(px(14.))
                    .pt(px(2.))
                    .flex_shrink_0()
                    .when(current, |mark| {
                        mark.child(Icon::new(IconName::Check).size(px(14.)))
                    }),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(SMALL))
                            .line_height(px(LINE - 2.))
                            .text_color(theme.foreground)
                            .child(shared(commit.title().to_owned())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(TINY + 1.))
                            .text_color(theme.muted_foreground)
                            .child(shared(commit_meta(commit, compare.now))),
                    ),
            )
    });
    let footer = listed.truncated.then(|| {
        note(
            "changes-commits-truncated",
            t!("changes.commits_truncated", reference = reference).to_string(),
            6.,
            cx,
        )
    });
    v_flex()
        .id("changes-commits")
        .test_support()
        .role(Role::List)
        .aria_label(shared(t!("changes.tab_commits")))
        .w_full()
        .px(px(6.))
        .pt(px(4.))
        .gap(px(2.))
        .children(rows)
        .children(footer)
        .into_any_element()
}

fn show_link(show: OnClick, cx: &App) -> AnyElement {
    div()
        .id("changes-show-hidden")
        .test_support()
        .role(Role::Button)
        .aria_label(shared(t!("changes.click_to_show")))
        .cursor_pointer()
        .underline()
        .text_color(cx.theme().foreground)
        .child(t!("changes.click_to_show").to_string())
        .on_click(show)
        .into_any_element()
}

fn status_word(status: Status) -> String {
    match status {
        Status::Added => t!("changes.added").to_string(),
        Status::Modified => t!("changes.modified").to_string(),
        Status::Deleted => t!("changes.deleted").to_string(),
    }
}

/// One repository's files under a header that folds them: its name, or
/// Other files for the files outside any, and how many it holds
/// (`RepositoryFileGroup`, `FlatFileList.tsx:207-237`).
fn group(
    root: &str,
    files: &[&ChangedFile],
    folded: bool,
    toggle: OnClick,
    open: &dyn Fn(&str) -> OnClick,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let name = if root.is_empty() {
        t!("changes.other_files").to_string()
    } else {
        root.to_owned()
    };
    let key = if root.is_empty() { "other" } else { root };
    let chevron = if folded {
        l10n::forward_icon(cx)
    } else {
        IconName::ChevronDown
    };
    let header = l10n::row(cx)
        .id(SharedString::from(format!("changes-group-{key}")))
        .test_support()
        .role(Role::Button)
        .aria_label(shared(t!(
            "changes.group",
            name = name.clone(),
            count = files.len()
        )))
        .aria_expanded(!folded)
        .w_full()
        .px(px(8.))
        .py(px(4.))
        .gap(px(6.))
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|row| row.bg(theme.muted))
        .on_click(toggle)
        .child(
            Icon::new(chevron)
                .size(px(14.))
                .text_color(theme.foreground),
        )
        .when(!root.is_empty(), |row| {
            row.child(
                lucide("git-branch")
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(TEXT))
                .text_color(theme.foreground)
                .child(name.clone()),
        )
        .child(
            div()
                .text_size(px(SMALL))
                .text_color(theme.muted_foreground)
                .child(files.len().to_string()),
        );
    v_flex()
        .id(SharedString::from(format!("changes-repository-{key}")))
        .test_support()
        .role(Role::Group)
        .aria_label(shared(name))
        .w_full()
        .gap(px(2.))
        .child(header)
        .when(!folded, |group| {
            group.children(files.iter().map(|file| row(file, open(&file.path), cx)))
        })
        .into_any_element()
}

fn row(file: &ChangedFile, open: OnClick, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let deleted = file.status == Status::Deleted;
    let (letter, tint) = match file.status {
        Status::Added => ("A", theme.success),
        Status::Modified => ("M", theme.warning),
        Status::Deleted => ("D", theme.danger),
    };
    let stat = match (file.added, file.removed) {
        (Some(added), Some(removed)) if added > 0 || removed > 0 => Some(
            l10n::row(cx)
                .id(SharedString::from(format!("changes-stat-{}", file.path)))
                .test_support()
                .aria_label(shared(t!(
                    "changes.lines",
                    added = added,
                    removed = removed
                )))
                .gap(px(4.))
                .font_family("monospace")
                .text_size(px(TINY))
                .child(div().text_color(theme.success).child(format!("+{added}")))
                .child(
                    div()
                        .text_color(theme.danger)
                        .child(format!("\u{2212}{removed}")),
                ),
        ),
        _ => None,
    };
    let size = file.bytes.filter(|_| !deleted).map(format_bytes);
    let word = status_word(file.status);
    let mut label = format!("{} {}", file.path, word);
    if let (Some(added), Some(removed)) = (file.added, file.removed) {
        label = format!(
            "{label}, {}",
            t!("changes.lines", added = added, removed = removed)
        );
    }
    l10n::row(cx)
        .id(SharedString::from(format!("changes-file-{}", file.path)))
        .test_support()
        .role(Role::ListItem)
        .aria_label(shared(label))
        .w_full()
        .h(px(ROW_HEIGHT))
        .ps(px(8.), cx)
        .pe(px(4.), cx)
        .gap_2()
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .when(deleted, |row| row.opacity(0.5))
        .when(!deleted, |row| row.hover(|row| row.bg(theme.muted)))
        .on_click(open)
        .child(
            l10n::row(cx)
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(Icon::new(IconName::File).size(px(14.)).text_color(muted))
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(200.))
                        .truncate()
                        .text_size(px(TEXT))
                        .text_color(theme.foreground)
                        .when(deleted, |name| name.line_through())
                        .child(file.name().to_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(SMALL))
                        .text_color(muted)
                        .child(file.dir_in_repository().to_owned()),
                ),
        )
        .child(
            l10n::row(cx)
                .w(px(STAT_WIDTH))
                .flex_shrink_0()
                .justify_end()
                .children(stat),
        )
        .child(
            div().w(px(BADGE_WIDTH)).flex_shrink_0().child(
                div()
                    .id(SharedString::from(format!("changes-status-{}", file.path)))
                    .test_support()
                    .aria_label(shared(word.clone()))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(shared(word.clone()))
                            .build(window, cx)
                    })
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(tint.opacity(0.1))
                    .text_color(tint)
                    .font_family("monospace")
                    .text_size(px(TINY))
                    .text_center()
                    .child(letter),
            ),
        )
        .child(
            div()
                .w(px(SIZE_WIDTH))
                .flex_shrink_0()
                .text_size(px(SMALL))
                .text_color(muted)
                .flex()
                .justify_end()
                .children(size),
        )
        .into_any_element()
}

/// The file open from the list: its place among the changed files with
/// Previous and Next, its path, then its line diff or the summary that
/// stands for one.
pub fn file_view(view: FileView, actions: FileActions, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let muted = theme.muted_foreground;
    let step = |id: &'static str, icon: Icon, label: String, click: Option<OnClick>| {
        let button = Button::new(id)
            .ghost()
            .xsmall()
            .w(px(CELL))
            .h(px(CELL))
            .icon(icon.size(px(14.)).text_color(muted))
            .tooltip(shared(label.clone()))
            .accessibility_label(shared(label));
        match click {
            Some(click) => button.on_click(click),
            None => button.disabled(true),
        }
    };
    let bar = l10n::row(cx)
        .w_full()
        .flex_shrink_0()
        .h(px(HEADER_HEIGHT))
        .px_2()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(step(
            "changes-previous",
            Icon::new(l10n::back_icon(cx)),
            t!("changes.previous").to_string(),
            actions.previous,
        ))
        .child(
            div()
                .id("changes-index")
                .test_support()
                .aria_label(shared(format!("{}/{}", view.index, view.count)))
                .text_size(px(TINY))
                .text_color(muted)
                .child(format!("{}/{}", view.index, view.count)),
        )
        .child(step(
            "changes-next",
            Icon::new(l10n::forward_icon(cx)),
            t!("changes.next").to_string(),
            actions.next,
        ))
        .child(
            div()
                .id("changes-path")
                .test_support()
                .aria_label(shared(view.file.path.clone()))
                .ms(px(6.), cx)
                .min_w_0()
                .truncate()
                .font_family("monospace")
                .text_size(px(SMALL))
                .text_color(muted)
                .child(view.file.path.clone()),
        );
    let centered = |id: &'static str, text: String| {
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(shared(text.clone()))
            .w_full()
            .pt(px(32.))
            .px_4()
            .flex()
            .justify_center()
            .text_center()
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .text_color(muted)
            .child(text)
            .into_any_element()
    };
    let body = match view.shown {
        Shown::Loading => centered(
            "changes-diff-loading",
            t!("changes.loading_diff").to_string(),
        ),
        Shown::Failed(message) => div()
            .id("changes-diff-failed")
            .test_support()
            .role(Role::Alert)
            .aria_label(shared(t!("changes.failed_to_load", message = message)))
            .w_full()
            .pt(px(32.))
            .px_4()
            .text_center()
            .text_size(px(TEXT))
            .text_color(theme.danger)
            .child(t!("changes.failed_to_load", message = message).to_string())
            .into_any_element(),
        Shown::Review(Review::Binary, _) => {
            centered("changes-binary", t!("changes.binary").to_string())
        }
        Shown::Review(Review::TooLarge, _) => {
            centered("changes-too-large", t!("changes.too_large").to_string())
        }
        Shown::Review(Review::Unavailable, _) => {
            centered("changes-unavailable", t!("changes.unavailable").to_string())
        }
        Shown::Review(Review::Text(_), Some(state)) => div()
            .id("changes-diff")
            .test_support()
            .role(Role::Document)
            .aria_label(shared(view.file.path.clone()))
            .size_full()
            .min_h_0()
            .child(
                Diff::new(state)
                    .header_visible(false)
                    .size_full()
                    .text_size(px(SMALL)),
            )
            .into_any_element(),
        Shown::Review(Review::Text(_), None) => centered(
            "changes-diff-loading",
            t!("changes.loading_diff").to_string(),
        ),
    };
    l10n::align_start(v_flex(), cx)
        .id("changes-file")
        .test_support()
        .role(Role::Region)
        .aria_label(shared(view.file.path.clone()))
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .bg(colors.card)
        .child(bar)
        .child(div().w_full().flex_1().min_h_0().child(body))
        .into_any_element()
}
