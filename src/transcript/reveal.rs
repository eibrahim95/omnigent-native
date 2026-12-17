//! Keyboard focus kept in sight. A browser scrolls the control Tab
//! reaches into view; GPUI moves focus only. A control wrapped here asks
//! for the scroll when keyboard focus arrives on it, and the transcript's
//! scroll answers by bringing it into view clear of the header above and
//! the fade below.

use std::cell::Cell;

use gpui_kit::component::button::Button;
use gpui_kit::{
    App, FocusHandle, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, canvas, div, point, px,
};

use super::view::{BOTTOM_FADE, HEADER, SNAP_GAP};

struct Watch {
    focus: FocusHandle,
    had: Cell<bool>,
}

/// `button`, given a focus handle that asks for it to be scrolled into view
/// on the frame keyboard focus reaches it. `key` names it uniquely.
#[derive(IntoElement)]
pub struct Revealed {
    key: SharedString,
    button: Button,
}

impl Revealed {
    pub fn new(key: impl Into<SharedString>, button: Button) -> Self {
        Self {
            key: key.into(),
            button,
        }
    }
}

impl RenderOnce for Revealed {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!("{}-reveal", self.key));
        let watch = window.use_keyed_state(key, cx, |_, cx| Watch {
            focus: cx.focus_handle(),
            had: Cell::new(false),
        });
        let focus = watch.read(cx).focus.clone();
        div()
            .relative()
            .flex_shrink_0()
            .child(self.button.track_focus(&focus))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let watch = watch.read(cx);
                        let has = watch.focus.contains_focused(window, cx);
                        let had = watch.had.replace(has);
                        if has && !had && window.last_input_was_keyboard() {
                            let clear = gpui_kit::Bounds::from_corners(
                                point(bounds.left(), bounds.top() - px(HEADER + SNAP_GAP)),
                                point(bounds.right(), bounds.bottom() + px(BOTTOM_FADE)),
                            );
                            window.request_autoscroll(clear);
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }
}
