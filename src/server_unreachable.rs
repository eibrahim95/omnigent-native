//! The note a window shows while its own server cannot be reached: the
//! official disconnected indicator's destructive pill and WifiOff icon
//! (`ChatIndicators.tsx:129-160`), with the design's copy. v0.24.0 shows no
//! such note for a server that goes away; the spec asks for one, so it
//! takes the look of the official pill that says a connection is lost.
//! Selecting it leads to the window's Connect form with the error, where
//! Connect retries the server and the address and the saved servers change
//! it, as the official setup page does after a failed load
//! (`main.js:1139-1146`).

use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, IntoElement, ParentElement as _, Styled as _, Window,
    div, px,
};
use rust_i18n::t;

use crate::{l10n, sessions::lucide, shared};

/// The pill's corners, padding and icon (`rounded-[12px] px-4 py-2`,
/// `size-3.5`), and the space under it (`mb-4`).
const RADIUS: f32 = 12.;
const PADDING_X: f32 = 16.;
const PADDING_Y: f32 = 8.;
const ICON: f32 = 14.;
const TEXT: f32 = 14.;
const LINE: f32 = 20.;

/// The pill, centred on its row.
pub fn pill(
    id: impl Into<ElementId>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let tone = theme.danger;
    let fill = theme.background.blend(tone.opacity(0.04));
    let label = shared(t!("connect.server_unreachable"));
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(
            Button::new(id)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(fill)
                        .foreground(tone)
                        .hover(fill.blend(tone.opacity(0.06)))
                        .active(fill.blend(tone.opacity(0.1))),
                )
                .accessibility_label(label.clone())
                .h_auto()
                .px(px(PADDING_X))
                .py(px(PADDING_Y))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(tone.opacity(0.32))
                .on_click(on_click)
                .child(
                    l10n::row(cx)
                        .items_center()
                        .gap_2()
                        .child(lucide("wifi-off").size(px(ICON)).text_color(tone))
                        .child(
                            div()
                                .text_size(px(TEXT))
                                .line_height(px(LINE))
                                .text_color(tone)
                                .child(label),
                        ),
                ),
        )
        .into_any_element()
}
