//! The menu bar strip and its menus, drawn as the Linux desktop draws an
//! application menu bar (`.proto-menubar*`): a 26 px strip of 13 px labels,
//! each opening a plain list of 23 px rows with its accelerator at the end.

use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    Action, AnyElement, App, BoxShadow, Context, ElementId, FocusHandle, InteractiveElement as _,
    IntoElement, KeyContext, KeyDownEvent, Keystroke, Menu, MouseButton, OwnedMenu, OwnedMenuItem,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, anchored, deferred, div, point, prelude::FluentBuilder as _, px,
};

use crate::l10n;
use crate::theme::AppColors;

/// The strip's content height; its 1 px bottom border makes it 26 px.
pub const STRIP_HEIGHT: f32 = 25.;
/// Labels and rows (`font: 400 13px/1`).
const TEXT: f32 = 13.;
/// A label's padding (`.proto-menubar-item`, `padding: 0 8px`).
const LABEL_INSET: f32 = 8.;
/// A menu's width floor and block padding (`min-width: 240px`, `padding: 4px 0`).
const MENU_MIN_WIDTH: f32 = 240.;
const MENU_PADDING: f32 = 4.;
/// A row's padding and the gap before its accelerator
/// (`.proto-menubar-row`, `padding: 5px 16px`, `gap: 24px`).
const ROW_BLOCK: f32 = 5.;
const ROW_INLINE: f32 = 16.;
const ACCELERATOR_GAP: f32 = 24.;
/// The space around a separator (`margin: 4px 0`).
const SEPARATOR_MARGIN: f32 = 4.;
/// The menu's shadow (`box-shadow: 0 4px 12px`). GPUI's blur radius
/// spreads twice as far as a CSS blur of the same length.
const SHADOW_BLUR: f32 = 6.;
/// The focus ring of a label reached from the keyboard (`outline: 2px`).
const FOCUS_RING: f32 = 2.;

/// The open menu and its highlighted row, `None` until the pointer or an
/// arrow key moves onto one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    menu: usize,
    row: Option<usize>,
}

pub struct MenuBar {
    menus: Vec<OwnedMenu>,
    labels: Vec<FocusHandle>,
    menu_focus: FocusHandle,
    open: Option<Open>,
    /// Where focus goes back to when the bar lets go of it, and where a
    /// picked item's action runs (so Edit acts on the field that had focus).
    return_focus: FocusHandle,
    fallback_focus: FocusHandle,
}

impl MenuBar {
    pub fn new(menus: Vec<Menu>, fallback_focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        let mut bar = Self {
            menus: Vec::new(),
            labels: Vec::new(),
            menu_focus: cx.focus_handle(),
            open: None,
            return_focus: fallback_focus.clone(),
            fallback_focus,
        };
        bar.set_menus(menus, cx);
        bar
    }

    /// Lists `menus`, closing the open one.
    pub fn set_menus(&mut self, menus: Vec<Menu>, cx: &mut Context<Self>) {
        self.menus = menus.into_iter().map(Menu::owned).collect();
        while self.labels.len() < self.menus.len() {
            self.labels.push(cx.focus_handle().tab_stop(true));
        }
        self.labels.truncate(self.menus.len());
        self.open = None;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// F10: focus moves to the first menu's label.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_focus(window, cx);
        self.open = None;
        if let Some(first) = self.labels.first() {
            first.focus(window, cx);
        }
        cx.notify();
    }

    fn owns(&self, focus: &FocusHandle) -> bool {
        *focus == self.menu_focus || self.labels.contains(focus)
    }

    fn remember_focus(&mut self, window: &Window, cx: &App) {
        match window.focused(cx) {
            Some(focused) if self.owns(&focused) => {}
            Some(focused) => self.return_focus = focused,
            None => self.return_focus = self.fallback_focus.clone(),
        }
    }

    fn open_menu(&mut self, menu: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open = Some(Open { menu, row: None });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the open menu; focus returns to its label when the keyboard
    /// closed it, else to where it was before the bar took it.
    fn close(&mut self, to_label: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        if to_label {
            self.labels[open.menu].focus(window, cx);
        } else {
            self.return_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.return_focus.focus(window, cx);
        cx.notify();
    }

    fn action(&self, menu: usize, row: usize) -> Option<Box<dyn Action>> {
        match self.menus.get(menu)?.items.get(row)? {
            OwnedMenuItem::Action {
                action, disabled, ..
            } if !disabled => Some(action.boxed_clone()),
            _ => None,
        }
    }

    fn pick(&mut self, menu: usize, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.action(menu, row) else {
            return;
        };
        self.leave(window, cx);
        window.dispatch_action(action, cx);
    }

    /// The next row that can run, `step` rows on from `from`, wrapping.
    fn step_row(&self, menu: usize, from: Option<usize>, forward: bool) -> Option<usize> {
        let count = self.menus.get(menu)?.items.len();
        let mut at = from;
        for _ in 0..count {
            let next = match (at, forward) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(at), true) => (at + 1) % count,
                (Some(at), false) => (at + count - 1) % count,
            };
            if self.action(menu, next).is_some() {
                return Some(next);
            }
            at = Some(next);
        }
        None
    }

    fn neighbour(&self, menu: usize, key: &str, cx: &App) -> Option<usize> {
        let count = self.menus.len();
        let forward = match (key, l10n::is_rtl(cx)) {
            ("right", false) | ("left", true) => true,
            ("left", false) | ("right", true) => false,
            _ => return None,
        };
        Some(if forward {
            (menu + 1) % count
        } else {
            (menu + count - 1) % count
        })
    }

    /// The labels' keys while no menu is open: the arrows move along the
    /// bar, Enter, Space or Down open the menu, Escape leaves the bar.
    fn label_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() || modified(event) {
            return;
        }
        let Some(menu) = self
            .labels
            .iter()
            .position(|label| label.is_focused(window))
        else {
            return;
        };
        let key = event.keystroke.key.as_str();
        match key {
            "left" | "right" => {
                if let Some(next) = self.neighbour(menu, key, cx) {
                    self.labels[next].focus(window, cx);
                    cx.notify();
                }
            }
            "enter" | "space" | "down" => self.open_menu(menu, window, cx),
            "escape" => self.leave(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The open menu's keys: Up and Down move over the rows that can run,
    /// Left and Right open the next menu, Enter or Space picks, Escape
    /// closes back to the label, Tab leaves the bar.
    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open else {
            return;
        };
        if modified(event) {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "down" | "up" => {
                let row = self.step_row(open.menu, open.row, key == "down");
                self.open = Some(Open { row, ..open });
                cx.notify();
            }
            "home" | "end" => {
                let row = self.step_row(open.menu, None, key == "home");
                self.open = Some(Open { row, ..open });
                cx.notify();
            }
            "left" | "right" => {
                if let Some(next) = self.neighbour(open.menu, key, cx) {
                    self.open_menu(next, window, cx);
                }
            }
            "enter" | "space" => {
                if let Some(row) = open.row {
                    self.pick(open.menu, row, window, cx);
                }
            }
            "escape" => self.close(true, window, cx),
            "tab" => self.leave(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_label(&self, menu: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = AppColors::of(cx);
        let open = self.open.is_some_and(|open| open.menu == menu);
        let focus = &self.labels[menu];
        let ring = !open && focus.is_focused(window);
        let name = self.menus[menu].name.clone();
        div()
            .id(ElementId::NamedInteger(
                "menu-bar-label".into(),
                menu as u64,
            ))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(name.clone())
            .aria_expanded(open)
            .track_focus(focus)
            .relative()
            .flex()
            .items_center()
            .h(px(STRIP_HEIGHT))
            .flex_shrink_0()
            .w(label_width(&name, window) + px(2. * LABEL_INSET))
            .px(px(LABEL_INSET))
            .when(open, |this| this.bg(colors.menu_bar_hover))
            .hover(|this| this.bg(colors.menu_bar_hover))
            .child(name)
            .when(ring, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(px(FOCUS_RING))
                        .border_color(cx.theme().ring),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if this.open.is_some_and(|open| open.menu == menu) {
                        this.leave(window, cx);
                    } else {
                        this.remember_focus(window, cx);
                        this.open_menu(menu, window, cx);
                    }
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered && this.open.is_some_and(|open| open.menu != menu) {
                    this.open_menu(menu, window, cx);
                }
            }))
            .when(open, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_full()
                        .inset_s(px(0.), cx)
                        .size_0()
                        .child(
                            deferred(
                                anchored()
                                    .anchor(if l10n::is_rtl(cx) {
                                        gpui_kit::Anchor::TopRight
                                    } else {
                                        gpui_kit::Anchor::TopLeft
                                    })
                                    .child(self.render_menu(menu, window, cx)),
                            )
                            .with_priority(2),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_menu(&self, menu: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = AppColors::of(cx);
        let highlighted = self.open.and_then(|open| open.row);
        let mut list = v_flex()
            .id("menu-bar-menu")
            .test_support()
            .role(Role::Menu)
            .aria_label(self.menus[menu].name.clone())
            .occlude()
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(Self::menu_key))
            .min_w(px(MENU_MIN_WIDTH))
            .py(px(MENU_PADDING))
            .bg(colors.menu_bar_menu)
            .text_color(colors.menu_bar_foreground)
            .border_1()
            .border_color(colors.menu_bar_border)
            .shadow(vec![BoxShadow {
                color: gpui_kit::black().opacity(0.25),
                offset: point(px(0.), px(4.)),
                blur_radius: px(SHADOW_BLUR),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(TEXT))
            .line_height(px(TEXT))
            .whitespace_nowrap()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (row, item) in self.menus[menu].items.iter().enumerate() {
            list = list.child(match item {
                OwnedMenuItem::Action {
                    name,
                    action,
                    disabled,
                    ..
                } => self.render_row(
                    menu,
                    row,
                    SharedString::from(name.clone()),
                    accelerator(action.as_ref(), window),
                    *disabled,
                    highlighted == Some(row),
                    cx,
                ),
                _ => div()
                    .flex_shrink_0()
                    .my(px(SEPARATOR_MARGIN))
                    .h(px(1.))
                    .bg(colors.menu_bar_border)
                    .into_any_element(),
            });
        }
        list.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        menu: usize,
        row: usize,
        name: SharedString,
        accelerator: Option<SharedString>,
        disabled: bool,
        highlighted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = AppColors::of(cx);
        l10n::row(cx)
            .id(ElementId::NamedInteger("menu-bar-item".into(), row as u64))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(name.clone())
            .aria_selected(highlighted)
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(ACCELERATOR_GAP))
            .px(px(ROW_INLINE))
            .py(px(ROW_BLOCK))
            .when(disabled, |this| this.text_color(colors.menu_bar_muted))
            .when(highlighted && !disabled, |this| {
                this.bg(colors.menu_bar_hover)
            })
            .child(name)
            .children(accelerator.map(|keys| div().text_color(colors.menu_bar_muted).child(keys)))
            .when(!disabled, |this| {
                this.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if let Some(open) = this.open.as_mut()
                        && open.menu == menu
                    {
                        if *hovered {
                            open.row = Some(row);
                        } else if open.row == Some(row) {
                            open.row = None;
                        }
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(menu, row, window, cx)))
            })
            .a11y_disabled(disabled)
            .into_any_element()
    }
}

/// A label's text width as shaped, unrounded. GPUI lays text out rounded
/// up to whole pixels, so labels sized by it drift right of where the
/// browser places them, a pixel every few labels.
fn label_width(name: &SharedString, window: &Window) -> gpui_kit::Pixels {
    let run = window.text_style().to_run(name.len());
    window
        .text_system()
        .shape_line(name.clone(), px(TEXT), &[run], None)
        .width
}

fn modified(event: &KeyDownEvent) -> bool {
    let modifiers = event.keystroke.modifiers;
    modifiers.control || modifiers.alt || modifiers.platform || modifiers.function
}

/// An item's accelerator as the Linux desktop writes it (`Ctrl+Shift+N`),
/// from the shortcut the app binds for its action everywhere.
fn accelerator(action: &dyn Action, window: &Window) -> Option<SharedString> {
    let binding =
        window.highest_precedence_binding_for_action_in_context(action, KeyContext::default())?;
    let key = binding.keystrokes().first()?;
    Some(
        Kbd::format(&Keystroke {
            modifiers: *key.modifiers(),
            key: key.key().into(),
            key_char: None,
        })
        .into(),
    )
}

impl Render for MenuBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels: Vec<_> = (0..self.menus.len())
            .map(|menu| self.render_label(menu, window, cx))
            .collect();
        let open = self.open.is_some();
        let viewport = window.viewport_size();
        l10n::row(cx)
            .id("menu-bar")
            .test_support()
            .role(Role::MenuBar)
            .flex_1()
            .h_full()
            .text_size(px(TEXT))
            .line_height(px(TEXT))
            .text_color(AppColors::of(cx).menu_bar_foreground)
            .on_key_down(cx.listener(Self::label_key))
            .children(labels)
            .when(open, |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        this.leave(window, cx)
                    }),
                )
                .child(
                    deferred(
                        anchored()
                            .position(point(px(0.), px(STRIP_HEIGHT + 1.)))
                            .child(
                                div()
                                    .id("menu-bar-backdrop")
                                    .occlude()
                                    .w(viewport.width)
                                    .h(viewport.height)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| this.leave(window, cx)),
                                    ),
                            ),
                    )
                    .with_priority(1),
                )
            })
    }
}
