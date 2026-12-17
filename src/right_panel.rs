//! The right panel beside a session's transcript: its strip of tabs
//! (Changes, Agents), the file open in Changes, and its close button
//! (`WorkspacePanel.tsx:2244-2290`, `workspacePanelTabs.ts:60-108`).

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px,
};
use rust_i18n::t;

use crate::l10n;
use crate::sessions::lucide;
use crate::shared;

pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The strip's height, as the official toolbar's `py-3` around its 24 px
/// tabs, with its bottom border.
pub const STRIP_HEIGHT: f32 = 46.;
const CELL: f32 = 24.;
const TEXT: f32 = 14.;

/// The panel's tabs, in the official order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Changes,
    Agents,
}

/// What the strip shows.
pub struct Strip<'a> {
    pub tab: Tab,
    /// The changed files listed, which the Changes tab's name counts.
    pub changed: usize,
    /// The name of the file open in Changes, shown as its own tab.
    pub file: Option<&'a str>,
}

/// What the strip's controls do.
pub struct StripActions {
    pub changes: OnClick,
    pub agents: OnClick,
    pub close: OnClick,
}

/// The strip: an icon tab each for Changes and Agents, the open file's tab
/// after a divider, and the close button at the end.
pub fn strip(strip: Strip, actions: StripActions, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let changes_label = if strip.changed > 0 {
        t!("changes.tab_count", count = strip.changed).to_string()
    } else {
        t!("changes.title").to_string()
    };
    let tab = |id: &'static str, icon: Icon, tooltip: String, label: String, selected: bool| {
        Button::new(id)
            .ghost()
            .xsmall()
            .selected(selected)
            .w(px(CELL))
            .h(px(CELL))
            .icon(icon.size(px(16.)))
            .tooltip(shared(tooltip))
            .accessibility_label(shared(label))
    };
    let file = strip.file.map(|name| {
        l10n::row(cx)
            .items_center()
            .gap_2()
            .child(div().w(px(1.)).h(px(14.)).bg(theme.border))
            .child(
                l10n::row(cx)
                    .id("panel-file-tab")
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(shared(name.to_owned()))
                    .h(px(CELL))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(6.))
                    .bg(theme.secondary)
                    .text_size(px(TEXT))
                    .text_color(theme.foreground)
                    .child(Icon::new(IconName::File).size(px(14.)).text_color(muted))
                    .child(div().truncate().child(name.to_owned())),
            )
    });
    l10n::row(cx)
        .id("panel-strip")
        .test_support()
        .role(Role::TabList)
        .w_full()
        .flex_shrink_0()
        .h(px(STRIP_HEIGHT))
        .px_2()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(
            tab(
                "panel-tab-changes",
                lucide("file-diff"),
                t!("changes.title").to_string(),
                changes_label,
                strip.tab == Tab::Changes && strip.file.is_none(),
            )
            .on_click(actions.changes),
        )
        .child(
            tab(
                "panel-tab-agents",
                Icon::new(IconName::Bot),
                t!("sub_agents.panel").to_string(),
                t!("sub_agents.panel").to_string(),
                strip.tab == Tab::Agents,
            )
            .on_click(actions.agents),
        )
        .children(file)
        .child(div().flex_1().min_w_0())
        .child(
            Button::new("panel-collapse")
                .ghost()
                .xsmall()
                .w(px(CELL))
                .h(px(CELL))
                .ms(px(4.), cx)
                .icon(lucide("x").size(px(14.)).text_color(muted))
                .tooltip(shared(t!("transcript.collapse_panel")))
                .accessibility_label(shared(t!("transcript.collapse_panel")))
                .on_click(actions.close),
        )
        .into_any_element()
}
