//! The official dropdown menus' look, shared by every menu the app draws
//! itself: the surface (`DropdownMenuContent`, `components/ui/dropdown-menu.tsx:33-55`),
//! the row highlight (`MenuItem`, `components/ui/menu-item.tsx`), the
//! separator and the backdrop that closes a menu on an outside click.

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, BoxShadow, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, anchored, deferred, div, point, px,
};

use crate::theme::AppColors;

/// A menu's corners (`rounded-[12px]`) and padding (`p-2`).
pub const RADIUS: f32 = 12.;
pub const PADDING: f32 = 8.;
/// The gap between a menu and its trigger (`sideOffset`).
pub const OFFSET: f32 = 4.;
/// A row's inline padding (`px-1.5`).
pub const ROW_INSET: f32 = 6.;
/// A row's corners (`rounded-md`).
pub const ROW_RADIUS: f32 = 6.;
/// A row's text (`text-ui`, 14 px) on the browser's line for it.
pub const ROW_TEXT: f32 = 14.;
pub const ROW_LINE: f32 = 22.4;
/// A row's block padding (`py-1`).
pub const ROW_PADDING: f32 = 4.;
/// A row's icon slot (`size-4`) and the gap after it (`gap-2`).
pub const ICON_BOX: f32 = 16.;
pub const ICON_GAP: f32 = 8.;
/// The separator's inline overhang (`-mx-1`) and the space around it (`my-1`).
const SEPARATOR_OVERHANG: f32 = 4.;
pub const SEPARATOR_MARGIN: f32 = 4.;

/// A one-line row's height in the official menu: its line in `py-1`.
pub const ROW_HEIGHT: f32 = ROW_LINE + 2. * ROW_PADDING;

/// Places a menu's blocks where the browser lays out the official menu.
/// The official rows are 30.4 px tall (a 22.4 px line), and GPUI snaps a
/// line to whole device pixels row by row, so a stack of them drifts up by
/// a pixel every few rows. Each block's height here runs from the device
/// pixel its official top snaps to, to the one its official bottom snaps
/// to, so no row is ever more than half a device pixel off.
#[derive(Debug, Default)]
pub struct Rhythm {
    top: f32,
}

impl Rhythm {
    /// The height to give the next block, `official` px tall in the
    /// official menu.
    pub fn next(&mut self, official: f32, window: &Window) -> Pixels {
        let top = window.pixel_snap(px(self.top));
        self.top += official;
        window.pixel_snap(px(self.top)) - top
    }
}

/// A highlighted menu row: muted, half as strong in dark mode
/// (`focus:bg-muted dark:focus:bg-muted/50`).
pub fn highlight(cx: &App) -> gpui_kit::Hsla {
    let muted = cx.theme().muted;
    if cx.theme().is_dark() {
        muted.opacity(0.5)
    } else {
        muted
    }
}

/// A menu's surface: 12 px corners, a hairline border, 8 px of padding and
/// the official menu shadow (`menu-surface`, `shadow-menu`).
pub fn surface(
    id: ElementId,
    min_width: f32,
    cx: &App,
) -> impl gpui_kit::Element
+ gpui_kit::ParentElement
+ gpui_kit::StatefulInteractiveElement
+ gpui_kit::Styled
+ gpui_kit::prelude::FluentBuilder
+ use<> {
    let colors = AppColors::of(cx);
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Menu)
        .occlude()
        .min_w(px(min_width))
        .p(px(PADDING))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(colors.menu_border)
        .bg(colors.menu_surface)
        .text_color(cx.theme().popover_foreground)
        .text_start(cx)
        .whitespace_nowrap()
        .shadow(vec![BoxShadow {
            color: colors.menu_shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(32.),
            spread_radius: px(-13.),
            inset: false,
        }])
}

/// The line between a menu's groups, `above` and `below` it the space the
/// official `my-1` leaves at the pixels the official menu lands on.
pub fn separator(above: f32, below: f32, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .mt(px(above))
        .mb(px(below))
        .mx(px(-SEPARATOR_OVERHANG))
        .h(px(1.))
        .bg(cx.theme().border)
}

/// An invisible layer over the whole window under an open menu: a press
/// anywhere outside the menu lands on it and closes the menu.
pub fn backdrop(
    id: impl Into<ElementId>,
    window: &Window,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let viewport = window.viewport_size();
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id(id)
                .occlude()
                .w(viewport.width)
                .h(viewport.height)
                .on_mouse_down(MouseButton::Left, close),
        ),
    )
    .with_priority(1)
}
