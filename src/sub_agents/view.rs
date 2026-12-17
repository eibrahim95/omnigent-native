//! How sub-agents are drawn: the Agents panel beside the transcript
//! (`SubagentsPanel.tsx` at v0.24.0), the rows of the composer pill's list
//! (`SubagentTaskIndicator.tsx`) and the composer's "Chatting with
//! sub-agent" tray (`SubagentComposerTray`, `ChatPage.tsx:2407-2425`).

use std::collections::HashSet;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::model::{Activity, Child, Load, Pill, Status, Tree};
use crate::l10n;
use crate::sessions::lucide;
use crate::shared;
use crate::theme::AppColors;

/// What a click does.
pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The panel's tab strip, as tall as the session header beside it.
pub const STRIP_HEIGHT: f32 = 46.;
/// The "Agents" header row (`h-11`).
const HEADER_HEIGHT: f32 = 44.;
const TEXT: f32 = 14.;
const LINE: f32 = 20.;
const LARGE: f32 = 16.;
/// The level step and the inset of a row (`rowPaddingLeft`,
/// `SubagentsPanel.tsx:363-372`).
const ROW_BASE: f32 = 14.;
const ROW_STEP: f32 = 90.;
const ROW_OFFSET: f32 = 26.;
const CELL: f32 = 24.;
/// The pill's list rows (`SubagentNavigationRow`).
const POPOVER_TEXT: f32 = 14.;
const POPOVER_SMALL: f32 = 12.;

/// The words for a status, as the official list and pill give them
/// (`childStatus`, `shell/subagentStatus.ts:92-130`).
pub fn status_label(status: &Status) -> String {
    match status.activity {
        Activity::Launching => t!("sub_agents.launching").to_string(),
        Activity::Working => t!("sub_agents.working").to_string(),
        Activity::Awaiting => t!("sub_agents.needs_response").to_string(),
        Activity::Done => t!("sub_agents.done").to_string(),
        Activity::Failed => t!("sub_agents.failed_status").to_string(),
        Activity::Disconnected => t!("sub_agents.disconnected").to_string(),
        Activity::Idle => t!("sub_agents.idle").to_string(),
        Activity::Other => status.other.clone().unwrap_or_default(),
    }
}

fn status_title(status: &Status) -> String {
    let label = status_label(status);
    match &status.details {
        Some(details) => t!(
            "sub_agents.status_details",
            status = label,
            details = details
        )
        .to_string(),
        None => label,
    }
}

/// The pill's name: how many sub-agents it counts and in which states
/// (`statusSummary`, `SubagentTaskIndicator.tsx:57-70`).
pub fn pill_summary(pill: &Pill) -> String {
    let tally = pill.tally();
    let mut parts = Vec::new();
    if tally.active > 0 {
        parts.push(t!("sub_agents.pill_active", count = tally.active).to_string());
    }
    if tally.awaiting > 0 {
        parts.push(t!("sub_agents.pill_awaiting", count = tally.awaiting).to_string());
    }
    if tally.disconnected > 0 {
        parts.push(t!("sub_agents.pill_disconnected", count = tally.disconnected).to_string());
    }
    if tally.failed == 1 {
        parts.push(t!("sub_agents.pill_failed_one", count = 1).to_string());
    } else if tally.failed > 1 {
        parts.push(t!("sub_agents.pill_failed_many", count = tally.failed).to_string());
    }
    let parts = parts.join(", ");
    match pill.rows.len() {
        1 => t!("sub_agents.pill_one", parts = parts).to_string(),
        count => t!("sub_agents.pill_many", count = count, parts = parts).to_string(),
    }
}

/// The icon that tells an agent's role from its type
/// (`iconForAgentType`, `SubagentsPanel.tsx:214-242`).
fn role_icon(tool: Option<&str>) -> Icon {
    let tool = tool.unwrap_or_default().to_lowercase();
    let has = |word: &str| tool.contains(word);
    if has("explore") {
        Icon::new(IconName::Search)
    } else if has("research") {
        Icon::new(IconName::BookOpen)
    } else if has("plan") || has("architect") {
        lucide("compass")
    } else if has("review") {
        lucide("scan-search")
    } else if has("test") {
        lucide("flask-conical")
    } else if has("doc") || has("writ") {
        Icon::new(IconName::FileText)
    } else if ["code", "eng", "dev", "front", "back"]
        .iter()
        .any(|word| has(word))
    {
        lucide("code-xml")
    } else {
        Icon::new(IconName::Bot)
    }
}

/// The small state tile before a sub-agent's name (`StatusAvatar`,
/// `SubagentsPanel.tsx:296-318`).
fn status_avatar(id: &str, status: &Status, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (bg, fg) = match status.activity {
        Activity::Awaiting => (theme.warning.opacity(0.15), theme.warning),
        Activity::Failed => (theme.danger.opacity(0.1), theme.danger),
        Activity::Done => (theme.success.opacity(0.1), theme.success),
        _ => (theme.muted, theme.muted_foreground),
    };
    let icon = match status.activity {
        Activity::Awaiting => Some(lucide("circle-question-mark")),
        Activity::Failed => Some(Icon::new(IconName::CircleAlert)),
        Activity::Disconnected => Some(lucide("unplug")),
        Activity::Other => Some(Icon::new(IconName::Ellipsis)),
        Activity::Done => Some(Icon::new(IconName::Check)),
        Activity::Idle => Some(Icon::new(IconName::Pause)),
        Activity::Launching | Activity::Working => None,
    };
    let title = status_title(status);
    div()
        .id(SharedString::from(format!("agents-row-{id}-status")))
        .test_support()
        .role(Role::Status)
        .aria_label(shared(title))
        .flex()
        .flex_shrink_0()
        .size(px(CELL))
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(bg)
        .text_color(fg)
        .child(match icon {
            Some(icon) => icon.size(px(14.)).text_color(fg).into_any_element(),
            None => crate::spinner::spinner(px(14.))
                .text_color(fg)
                .into_any_element(),
        })
        .into_any_element()
}

/// The status at the end of a row of the pill's list: a spinner while
/// under way, else a dot, with its words (`SubagentStateIndicator`,
/// `SubagentTaskIndicator.tsx:72-101`).
pub fn pill_state(id: &str, activity: Activity, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = match activity {
        Activity::Awaiting => theme.warning,
        Activity::Failed => theme.danger,
        _ => theme.muted_foreground,
    };
    let label = status_label(&Status {
        activity,
        other: None,
        details: None,
    });
    l10n::row(cx)
        .id(SharedString::from(format!("composer-subagent-{id}-status")))
        .test_support()
        .role(Role::Status)
        .aria_label(shared(label.clone()))
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .text_size(px(POPOVER_SMALL))
        .line_height(px(16.))
        .text_color(color)
        .child(if activity.running() {
            crate::spinner::spinner(px(12.))
                .text_color(theme.muted_foreground)
                .into_any_element()
        } else {
            div()
                .size(px(6.))
                .rounded_full()
                .bg(color)
                .into_any_element()
        })
        .child(label)
        .into_any_element()
}

/// One row of the pill's list: the bot, the name, its status and, when it
/// differs from the name, the agent type (`SubagentNavigationRow`,
/// `SubagentTaskIndicator.tsx:103-145`).
pub fn pill_row(row: &super::model::PillRow, open: OnClick, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let label = row
        .label
        .clone()
        .unwrap_or_else(|| t!("sub_agents.sub_agent").to_string());
    let hover = theme.accent.opacity(0.6);
    l10n::row(cx)
        .id(SharedString::from(format!("composer-subagent-{}", row.id)))
        .test_support()
        .role(Role::Link)
        .aria_label(shared(label.clone()))
        .w_full()
        .items_start()
        .gap_2()
        .px(px(4.))
        .py_2()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
        .on_click(open)
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .size(px(20.))
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::Bot)
                        .size(px(16.))
                        .text_color(theme.muted_foreground),
                ),
        )
        .child(
            l10n::align_start(v_flex(), cx)
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    l10n::row(cx)
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_start(cx)
                                .text_size(px(POPOVER_TEXT))
                                .line_height(px(LINE))
                                .text_color(theme.foreground)
                                .child(label),
                        )
                        .child(pill_state(&row.id, row.activity, cx)),
                )
                .when_some(row.tool.clone(), |body, tool| {
                    body.child(
                        div()
                            .truncate()
                            .text_start(cx)
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(POPOVER_SMALL))
                            .line_height(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(tool),
                    )
                }),
        )
        .into_any_element()
}

/// The "Chatting with sub-agent **label**" tray above the workspace
/// strip of a sub-agent's composer, tucked under the strip.
pub fn tray(label: &str, inset: f32, tuck: f32, radius: f32, cx: &App) -> AnyElement {
    let colors = AppColors::of(cx);
    let accent = colors.brand_accent;
    let lead = t!("sub_agents.tray").to_string();
    l10n::row(cx)
        .id("composer-subagent-tray")
        .test_support()
        .role(Role::Status)
        .aria_label(shared(format!("{lead} {label}")))
        .mx(px(inset))
        .mb(px(-tuck))
        .px_4()
        .pt(px(6.))
        .pb(px(22.))
        .items_center()
        .gap(px(6.))
        .rounded_t(px(radius))
        .bg(accent.opacity(0.1))
        .text_size(px(TEXT))
        .line_height(px(LINE))
        .text_color(accent)
        .child(
            Icon::new(IconName::Bot)
                .size(px(14.))
                .text_color(accent)
                .flex_shrink_0(),
        )
        .child(
            l10n::row(cx)
                .min_w_0()
                .gap(px(4.))
                .child(div().flex_shrink_0().child(lead))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label.to_owned()),
                ),
        )
        .into_any_element()
}

/// The Agents panel's parts the page hands it.
pub struct Panel<'a> {
    pub tree: &'a Tree,
    /// List or Graph, as the header's switch picks.
    pub mode: Mode,
    /// The graph's top node, once the delegation root is known.
    pub root: Option<&'a super::graph::Root>,
    /// Where the graph sits; `None` fits it to the panel.
    pub view: Option<super::graph::View>,
    /// The graph area's size as last drawn, which fitting needs.
    pub measured: &'a Measured,
    /// The session shown in the main pane, whose row is highlighted.
    pub viewing: &'a str,
    /// The root session's agent name.
    pub root_name: Option<&'a str>,
    pub collapsed: &'a HashSet<String>,
}

/// What the panel's controls do.
pub struct PanelActions<'a> {
    pub open: &'a dyn Fn(&str) -> OnClick,
    pub toggle: &'a dyn Fn(&str) -> OnClick,
}

/// What the header's List and Graph switch does.
pub struct ModeActions {
    pub list: OnClick,
    pub graph: OnClick,
}

/// What the graph's controls do.
pub struct GraphActions {
    pub zoom_in: OnClick,
    pub zoom_out: OnClick,
    pub fit: OnClick,
    /// The viewer scrolled over the graph by this many pixels.
    pub pan: OnPan,
}

pub type OnPan = Box<dyn Fn(f32, f32, &mut Window, &mut App) + 'static>;

type Segment = ((f32, f32), (f32, f32), bool);

/// The Agents panel's two views (`SubagentsPanel.tsx:96-124`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    List,
    Graph,
}

/// The graph area's last drawn size, shared with the page that owns the
/// panel so it can fit the graph to it.
pub type Measured = std::rc::Rc<std::cell::Cell<Option<(f32, f32)>>>;

/// The right panel's Agents tab: the "Agents" header with its List and
/// Graph switch, then the root and its sub-agents, each under its own
/// parent (`SubagentsPanel.tsx:83-158`).
pub fn panel(
    panel: Panel,
    actions: PanelActions,
    modes: ModeActions,
    graph_actions: GraphActions,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let muted = theme.muted_foreground;
    let icon_button = |id: &'static str, icon: Icon, label: String| {
        Button::new(id)
            .ghost()
            .xsmall()
            .w(px(CELL))
            .h(px(CELL))
            .icon(icon.size(px(14.)).text_color(muted))
            .tooltip(shared(label.clone()))
            .accessibility_label(shared(label))
    };
    let header = l10n::row(cx)
        .w_full()
        .flex_shrink_0()
        .h(px(HEADER_HEIGHT))
        .px_2()
        .gap(px(2.))
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .id("agents-heading")
                .test_support()
                .role(Role::Heading)
                .ps(px(4.), cx)
                .text_size(px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(shared(t!("sub_agents.panel"))),
        )
        .child(div().flex_1())
        .child(
            icon_button(
                "agents-list-view",
                lucide("list"),
                t!("sub_agents.list_view").to_string(),
            )
            .selected(panel.mode == Mode::List)
            .on_click(modes.list),
        )
        .child(
            icon_button(
                "agents-graph-view",
                Icon::new(IconName::Network),
                t!("sub_agents.graph_view").to_string(),
            )
            .selected(panel.mode == Mode::Graph)
            .on_click(modes.graph),
        );
    let note = |id: &'static str, text: String| {
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(shared(text.clone()))
            .w_full()
            .px_4()
            .py_8()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_center()
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .text_color(muted)
            .child(text)
            .into_any_element()
    };
    let body = match panel.tree.load {
        Load::Loading if panel.tree.children().is_empty() => {
            note("agents-loading", t!("sub_agents.loading").to_string())
        }
        Load::Failed => note("agents-failed", t!("sub_agents.failed").to_string()),
        _ => match (panel.mode, panel.root) {
            (Mode::Graph, Some(root)) => graph(&panel, root, &actions, graph_actions, cx),
            (Mode::Graph, None) => note("agents-loading", t!("sub_agents.loading").to_string()),
            (Mode::List, _) => list(&panel, &actions, cx),
        },
    };
    l10n::align_start(v_flex(), cx)
        .id("agents-panel")
        .test_support()
        .role(Role::Region)
        .aria_label(shared(t!("sub_agents.panel")))
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .bg(colors.card)
        .child(header)
        .child(body)
        .into_any_element()
}

fn list(panel: &Panel, actions: &PanelActions, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let root = &panel.tree.root;
    let rows = panel.tree.rows();
    let hidden = |child: &Child| {
        let mut parent = child.parent_id.as_str();
        while parent != root.as_str() {
            if panel.collapsed.contains(parent) {
                return true;
            }
            match panel.tree.find(parent) {
                Some(up) => parent = up.parent_id.as_str(),
                None => return false,
            }
        }
        false
    };
    let main_active = panel.viewing == root;
    let main = l10n::row(cx)
        .id("agents-main-row")
        .test_support()
        .role(Role::Link)
        .aria_label(shared(
            panel
                .root_name
                .map(str::to_owned)
                .unwrap_or_else(|| t!("sub_agents.main").to_string()),
        ))
        .w_full()
        .px(px(10.))
        .py_2()
        .gap(px(2.))
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .map(|row| {
            if main_active {
                row.bg(theme.accent)
            } else {
                let hover = theme.muted;
                row.hover(move |row| row.bg(hover))
            }
        })
        .on_click((actions.open)(root))
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .size(px(32.))
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(
                    Icon::new(IconName::Bot)
                        .size(px(20.))
                        .text_color(theme.foreground),
                ),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .ps(px(4.), cx)
                .text_size(px(LARGE))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(
                    panel
                        .root_name
                        .map(str::to_owned)
                        .unwrap_or_else(|| t!("sub_agents.main").to_string()),
                ),
        );
    let empty = (panel.tree.load == Load::Loaded && rows.is_empty()).then(|| {
        div()
            .id("agents-empty")
            .test_support()
            .role(Role::Status)
            .aria_label(shared(t!("sub_agents.empty")))
            .px(px(10.))
            .py_2()
            .text_start(cx)
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .text_color(theme.muted_foreground)
            .child(shared(t!("sub_agents.empty")))
    });
    let rows: Vec<AnyElement> = rows
        .into_iter()
        .filter(|row| !hidden(row.child))
        .map(|row| {
            let collapsed = panel.collapsed.contains(&row.child.id);
            render_row(row, panel.viewing == row.child.id, collapsed, actions, cx)
        })
        .collect();
    l10n::align_start(v_flex(), cx)
        .id("agents-list")
        .test_support()
        .role(Role::List)
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .px_2()
        .py_2()
        .gap(px(1.))
        .child(main)
        .children(empty)
        .children(rows)
        .into_any_element()
}

fn render_row(
    row: super::model::Row,
    active: bool,
    collapsed: bool,
    actions: &PanelActions,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let child = row.child;
    let status = child.status();
    let dim = !active && matches!(status.activity, Activity::Done | Activity::Idle);
    let inset =
        ROW_BASE + (row.depth as f32 - 1.) * ROW_STEP - if row.depth > 1 { ROW_OFFSET } else { 0. };
    let label = child.label();
    let connector = if row.parent {
        div().size(px(CELL)).flex_shrink_0().into_any_element()
    } else {
        let icon = if row.depth == 1 {
            lucide("circle-dot")
        } else {
            lucide(if l10n::is_rtl(cx) {
                "corner-down-left"
            } else {
                "corner-down-right"
            })
        };
        div()
            .flex()
            .flex_shrink_0()
            .size(px(CELL))
            .items_center()
            .justify_center()
            .child(
                icon.size(px(16.))
                    .text_color(theme.muted_foreground.opacity(0.6)),
            )
            .into_any_element()
    };
    let toggle = row.parent.then(|| {
        let label = if collapsed {
            t!("sub_agents.expand")
        } else {
            t!("sub_agents.collapse")
        };
        let icon = if collapsed {
            l10n::forward_icon(cx)
        } else {
            IconName::ChevronDown
        };
        div().absolute().top(px(4.)).inset_s(px(inset), cx).child(
            Button::new(SharedString::from(format!(
                "agents-row-{}-toggle",
                child.id
            )))
            .ghost()
            .xsmall()
            .w(px(CELL))
            .h(px(CELL))
            .icon(
                Icon::new(icon)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .accessibility_label(shared(label))
            .on_click((actions.toggle)(&child.id)),
        )
    });
    let hover = theme.muted;
    div()
        .id(SharedString::from(format!("agents-item-{}", child.id)))
        .relative()
        .w_full()
        .child(
            l10n::row(cx)
                .id(ElementId::Name(format!("agents-row-{}", child.id).into()))
                .test_support()
                .role(Role::Link)
                .aria_label(shared(label.clone()))
                .w_full()
                .ps(px(inset), cx)
                .pe(px(4.), cx)
                .py(px(4.))
                .gap_2()
                .items_start()
                .rounded(px(6.))
                .cursor_pointer()
                .map(|row| {
                    if active {
                        row.bg(theme.accent)
                    } else {
                        row.hover(move |row| row.bg(hover))
                    }
                })
                .when(dim, |row| row.opacity(0.6))
                .on_click((actions.open)(&child.id))
                .child(connector)
                .child(status_avatar(&child.id, &status, cx))
                .child(
                    l10n::align_start(v_flex(), cx)
                        .flex_1()
                        .min_w_0()
                        .child(
                            l10n::row(cx)
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_shrink_0()
                                        .size(px(CELL))
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            role_icon(child.tool.as_deref())
                                                .size(px(16.))
                                                .text_color(theme.muted_foreground),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_start(cx)
                                        .text_size(px(TEXT))
                                        .line_height(px(CELL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(label),
                                ),
                        )
                        .when_some(child.last_message_preview.clone(), |body, preview| {
                            body.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "agents-row-{}-preview",
                                        child.id
                                    )))
                                    .test_support()
                                    .aria_label(shared(preview.clone()))
                                    .w_full()
                                    .mt(px(2.))
                                    .truncate()
                                    .text_start(cx)
                                    .text_size(px(TEXT))
                                    .line_height(px(LINE))
                                    .text_color(theme.muted_foreground)
                                    .child(preview.replace('\n', " ")),
                            )
                        }),
                ),
        )
        .children(toggle)
        .into_any_element()
}

/// The node size and type at zoom 1 (`AgentNodeComponent`,
/// `SubagentsGraphView.tsx:56-97`).
const NODE_PAD_X: f32 = 12.;
const NODE_PAD_Y: f32 = 8.;
const NODE_RADIUS: f32 = 8.;
const NODE_TEXT: f32 = 14.;
const NODE_SMALL: f32 = 10.;
const NODE_DOT: f32 = 8.;
const HANDLE: f32 = 6.;
/// The background's dot spacing (React Flow `Background`, `gap` 20).
const DOT_GAP: f32 = 20.;
const ZOOM_BUTTON: f32 = 28.;

/// The Graph view: the whole delegation tree from its root, one node per
/// session and one line per parent and child, fitted to the panel, with
/// Zoom in, Zoom out and Fit view in the end corner
/// (`SubagentsGraphView.tsx:216-245`).
fn graph(
    panel: &Panel,
    root: &super::graph::Root,
    actions: &PanelActions,
    graph_actions: GraphActions,
    cx: &App,
) -> AnyElement {
    use super::graph::{self as layout, NODE_HEIGHT, NODE_WIDTH};
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let graph = layout::layout(panel.tree, root);
    let (width, height) = panel.measured.get().unwrap_or((0., 0.));
    let view = panel
        .view
        .unwrap_or_else(|| layout::fit(&graph, width, height));
    let zoom = view.zoom;
    let at = |x: f32, y: f32| (view.x + x * zoom, view.y + y * zoom);
    let edge_color = theme.muted_foreground;
    let dot_color = theme.muted_foreground.opacity(0.35);
    let edges: Vec<Segment> = graph
        .edges
        .iter()
        .map(|edge| {
            (
                at(edge.from.0, edge.from.1),
                at(edge.to.0, edge.to.1),
                edge.working,
            )
        })
        .collect();
    let measured = panel.measured.clone();
    let backdrop = gpui_kit::canvas(
        move |bounds, window, _| {
            let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if measured.get() != Some(size) {
                measured.set(Some(size));
                window.refresh();
            }
            bounds
        },
        move |_, bounds, window, _| {
            let origin = bounds.origin;
            let gap = DOT_GAP * zoom;
            if gap >= 4. {
                let start_x = view.x.rem_euclid(gap);
                let start_y = view.y.rem_euclid(gap);
                let mut y = start_y;
                while y < f32::from(bounds.size.height) {
                    let mut x = start_x;
                    while x < f32::from(bounds.size.width) {
                        window.paint_quad(gpui_kit::fill(
                            gpui_kit::Bounds::new(
                                origin + gpui_kit::point(px(x - 0.5), px(y - 0.5)),
                                gpui_kit::size(px(1.), px(1.)),
                            ),
                            dot_color,
                        ));
                        x += gap;
                    }
                    y += gap;
                }
            }
            for (from, to, working) in &edges {
                let start = origin + gpui_kit::point(px(from.0), px(from.1));
                let end = origin + gpui_kit::point(px(to.0), px(to.1));
                let bend = (to.1 - from.1).abs() / 2.;
                let mut path = gpui_kit::PathBuilder::stroke(px(1.5));
                if *working {
                    path = path.dash_array(&[px(5.), px(5.)]);
                }
                path.move_to(start);
                path.cubic_bezier_to(
                    end,
                    start + gpui_kit::point(px(0.), px(bend)),
                    end - gpui_kit::point(px(0.), px(bend)),
                );
                if let Ok(path) = path.build() {
                    let opacity = if *working { 0.6 } else { 0.3 };
                    window.paint_path(path, edge_color.opacity(opacity));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let measured_yet = panel.measured.get().is_some();
    let nodes: Vec<AnyElement> = if measured_yet {
        graph
            .nodes
            .iter()
            .map(|node| {
                let (x, y) = at(node.x, node.y);
                let place = gpui_kit::Bounds::new(
                    gpui_kit::point(px(x), px(y)),
                    gpui_kit::size(px(NODE_WIDTH * zoom), px(NODE_HEIGHT * zoom)),
                );
                graph_node(node, panel.viewing == node.id, zoom, place, actions, cx)
            })
            .collect()
    } else {
        Vec::new()
    };
    let only_root = panel.tree.load == Load::Loaded && panel.tree.children().is_empty();
    let empty = only_root.then(|| {
        div()
            .id("agents-graph-empty")
            .test_support()
            .role(Role::Status)
            .aria_label(shared(t!("sub_agents.empty")))
            .absolute()
            .top(px(12.))
            .inset_s(px(12.), cx)
            .text_size(px(13.))
            .text_color(theme.muted_foreground)
            .child(shared(t!("sub_agents.empty")))
    });
    let zoom_button = |id: &'static str, icon: &'static str, label: String, click: OnClick| {
        Button::new(id)
            .outline()
            .xsmall()
            .w(px(ZOOM_BUTTON))
            .h(px(ZOOM_BUTTON))
            .bg(colors.card)
            .icon(
                lucide(icon)
                    .size(px(16.))
                    .text_color(theme.muted_foreground),
            )
            .tooltip(shared(label.clone()))
            .accessibility_label(shared(label))
            .on_click(click)
    };
    let GraphActions {
        zoom_in,
        zoom_out,
        fit,
        pan,
    } = graph_actions;
    let controls = v_flex()
        .absolute()
        .bottom(px(12.))
        .inset_e(px(12.), cx)
        .gap_1()
        .child(zoom_button(
            "agents-graph-zoom-in",
            "zoom-in",
            t!("sub_agents.zoom_in").to_string(),
            zoom_in,
        ))
        .child(zoom_button(
            "agents-graph-zoom-out",
            "zoom-out",
            t!("sub_agents.zoom_out").to_string(),
            zoom_out,
        ))
        .child(zoom_button(
            "agents-graph-fit",
            "maximize-2",
            t!("sub_agents.fit_view").to_string(),
            fit,
        ));
    div()
        .id("agents-graph")
        .test_support()
        .role(Role::Group)
        .aria_label(shared(t!("sub_agents.graph_view")))
        .relative()
        .w_full()
        .flex_1()
        .min_h(px(200.))
        .overflow_hidden()
        .bg(colors.card)
        .on_scroll(move |event, window, cx| {
            let delta = event.delta.pixel_delta(px(20.));
            pan(f32::from(delta.x), f32::from(delta.y), window, cx);
        })
        .child(backdrop)
        .children(nodes)
        .children(empty)
        .child(controls)
        .into_any_element()
}

/// One node: the session's name and status mark, its last reply and its
/// status words while it is not idle or done, tinted by what it is doing;
/// the session in the main pane has a ring.
fn graph_node(
    node: &super::graph::Node,
    active: bool,
    zoom: f32,
    place: gpui_kit::Bounds<gpui_kit::Pixels>,
    actions: &PanelActions,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let z = |value: f32| px(value * zoom);
    let quiet = theme.muted_foreground;
    let (border, background) = match node.status.activity {
        Activity::Working => (
            colors.brand_accent,
            colors.card.blend(colors.brand_accent.opacity(0.05)),
        ),
        Activity::Awaiting => (
            theme.warning,
            colors.card.blend(theme.warning.opacity(0.05)),
        ),
        Activity::Failed => (theme.danger, colors.card.blend(theme.danger.opacity(0.05))),
        Activity::Launching => (
            quiet.opacity(0.4),
            colors.card.blend(theme.muted.opacity(0.3)),
        ),
        _ => (quiet.opacity(0.3), colors.card),
    };
    let mark = match node.status.activity {
        Activity::Working => crate::spinner::spinner(z(12.))
            .text_color(quiet)
            .into_any_element(),
        Activity::Awaiting => div()
            .px(z(4.))
            .rounded(z(4.))
            .bg(theme.warning.opacity(0.15))
            .text_size(z(9.))
            .line_height(z(12.))
            .text_color(theme.warning)
            .child("!")
            .into_any_element(),
        activity => div()
            .flex_shrink_0()
            .size(z(NODE_DOT))
            .rounded_full()
            .bg(dot_color(activity, cx))
            .into_any_element(),
    };
    let words = status_label(&node.status);
    let handle = |top: bool| {
        let element = div()
            .absolute()
            .size(z(HANDLE))
            .rounded_full()
            .bg(quiet.opacity(0.4))
            .left(px((super::graph::NODE_WIDTH - HANDLE) / 2. * zoom));
        if top {
            element.top(z(-HANDLE / 2.))
        } else {
            element.bottom(z(-HANDLE / 2.))
        }
    };
    let card = l10n::align_start(v_flex(), cx)
        .w_full()
        .min_h(place.size.height)
        .px(z(NODE_PAD_X))
        .py(z(NODE_PAD_Y))
        .rounded(z(NODE_RADIUS))
        .border_1()
        .border_color(border)
        .bg(background)
        .shadow_sm()
        .child(
            l10n::row(cx)
                .w_full()
                .items_center()
                .gap(z(6.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(z(NODE_TEXT))
                        .line_height(z(NODE_TEXT * 1.25))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(node.label.clone()),
                )
                .child(div().flex_1())
                .child(mark),
        )
        .when_some(node.preview.clone(), |card, preview| {
            card.child(
                div()
                    .w_full()
                    .mt(z(4.))
                    .truncate()
                    .text_size(z(NODE_SMALL))
                    .line_height(z(NODE_SMALL * 1.25))
                    .text_color(quiet)
                    .child(preview),
            )
        })
        .when(
            !matches!(node.status.activity, Activity::Idle | Activity::Done),
            |card| {
                card.child(
                    div()
                        .mt(z(2.))
                        .text_size(z(NODE_SMALL))
                        .line_height(z(NODE_SMALL * 1.5))
                        .text_color(quiet)
                        .child(words.clone()),
                )
            },
        );
    let ring = theme.ring;
    div()
        .id(SharedString::from(format!("agents-graph-node-{}", node.id)))
        .absolute()
        .left(place.origin.x)
        .top(place.origin.y)
        .w(place.size.width)
        .min_h(place.size.height)
        .test_support()
        .role(Role::Link)
        .aria_label(shared(match &node.parent {
            Some(parent) => t!(
                "sub_agents.graph_child",
                name = node.label,
                status = words,
                parent = parent
            ),
            None => t!("sub_agents.graph_node", name = node.label, status = words),
        }))
        .cursor_pointer()
        .when(active, |element| {
            element
                .p(px(1.))
                .rounded(z(NODE_RADIUS + 2.))
                .border_2()
                .border_color(ring)
        })
        .on_click((actions.open)(&node.id))
        .child(card)
        .child(handle(true))
        .child(handle(false))
        .into_any_element()
}

/// A status dot's colour, shared by the list and the graph
/// (`activityDotClassName`, `shell/subagentStatus.ts:55-83`).
fn dot_color(activity: Activity, cx: &App) -> gpui_kit::Hsla {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    match activity {
        Activity::Done | Activity::Idle => colors.session_active.opacity(0.55),
        Activity::Launching => colors.session_active.opacity(0.7),
        Activity::Failed => theme.danger,
        Activity::Disconnected => theme.muted_foreground,
        _ => theme.muted_foreground.opacity(0.55),
    }
}
