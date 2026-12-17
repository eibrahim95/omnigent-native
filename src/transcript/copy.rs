//! A copy button: writes a source string to the clipboard and shows a
//! check for 2 s, as the official message and code copies do
//! (`chatBubbleParts.tsx:1066-1080`; Streamdown's copy, timeout 2000).
//! It writes the string it was given whole, never what the view draws.

use std::time::Duration;

use gpui_kit::component::{Icon, IconName, button::Button};
use gpui_kit::{
    App, ClipboardItem, IntoElement, RenderOnce, SharedString, Styled as _, Task, Window,
    prelude::FluentBuilder as _, px,
};

use super::reveal::Revealed;

/// How long a copy shows as done.
pub const COPIED_FOR: Duration = Duration::from_secs(2);
/// The icon (`size-3.5`, 14 px).
const ICON: f32 = 14.;

/// `button`, given the copy icon and a click that copies `text`. While it
/// shows the check, it reads as `copied` to a screen reader and a click
/// does nothing, as the official copy ignores one then.
#[derive(IntoElement)]
pub struct CopyButton {
    id: SharedString,
    button: Button,
    text: SharedString,
    copied: SharedString,
}

#[derive(Default)]
struct Copied {
    on: bool,
    _reset: Option<Task<()>>,
}

impl CopyButton {
    pub fn new(
        id: impl Into<SharedString>,
        button: Button,
        text: impl Into<SharedString>,
        copied: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            button,
            text: text.into(),
            copied: copied.into(),
        }
    }
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Copied::default());
        let on = state.read(cx).on;
        let text = self.text;
        let button = self
            .button
            .icon(Icon::new(if on { IconName::Check } else { IconName::Copy }).size(px(ICON)))
            .when(on, |button| button.accessibility_label(self.copied))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                if state.read(cx).on {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                let weak = state.downgrade();
                let reset = cx.spawn(async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    weak.update(cx, |copied, cx| {
                        copied.on = false;
                        cx.notify();
                    })
                    .ok();
                });
                state.update(cx, |copied, cx| {
                    copied.on = true;
                    copied._reset = Some(reset);
                    cx.notify();
                });
            });
        Revealed::new(self.id, button)
    }
}
