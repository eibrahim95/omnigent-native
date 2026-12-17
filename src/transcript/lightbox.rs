//! A sent image at full size over the window, as the official preview
//! shows it (`ImageLightboxProvider` and `ZoomViewer`,
//! `ImageLightbox.tsx`): the image fitted on a dimmed stage, a close
//! button, and a pill to zoom out, reset, zoom in and download. The wheel
//! and a double click zoom, a drag pans a zoomed image, and Escape or a
//! click on the stage around the image closes it.

use std::path::PathBuf;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, CursorStyle, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, Role, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, anchored, deferred,
    div, img, point, px,
};
use rust_i18n::t;

use super::sent_image::Sent;
use crate::l10n;
use crate::sessions::lucide;
use crate::shared;
use crate::theme::AppColors;

/// Zoom bounds and step: 1 fits the image to the stage (`MIN_ZOOM`,
/// `MAX_ZOOM`, `ZOOM_STEP`).
pub const MIN_ZOOM: f32 = 1.;
pub const MAX_ZOOM: f32 = 8.;
const ZOOM_STEP: f32 = 0.25;

/// The most of the window a fitted image takes (`max-w-[94vw]`,
/// `max-h-[92vh]`).
const FIT_WIDTH: f32 = 0.94;
const FIT_HEIGHT: f32 = 0.92;

/// Pointer travel that tells a pan from a click (`DRAG_SLOP_PX`).
const DRAG_SLOP: f32 = 4.;

/// The close button's and the pill's distance from the window's edges
/// (`top-3 right-3`, `bottom-3`).
const EDGE: f32 = 12.;

pub enum LightboxEvent {
    Closed,
}

/// A pan under way: where the pointer went down, less the offset then.
struct Drag {
    start: Point<Pixels>,
    origin: Point<Pixels>,
}

pub struct Lightbox {
    sent: Sent,
    label: SharedString,
    zoom: f32,
    offset: Point<Pixels>,
    drag: Option<Drag>,
    /// The pointer moved past the slop since it went down, so its click
    /// is not a dismiss.
    panned: bool,
    saving: bool,
    focus: FocusHandle,
}

impl EventEmitter<LightboxEvent> for Lightbox {}

impl Lightbox {
    pub fn new(sent: Sent, label: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            sent,
            label,
            zoom: MIN_ZOOM,
            offset: Point::default(),
            drag: None,
            panned: false,
            saving: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(LightboxEvent::Closed);
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if self.zoom == MIN_ZOOM {
            self.offset = Point::default();
        }
        cx.notify();
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        let zoom = if self.zoom > MIN_ZOOM { MIN_ZOOM } else { 2. };
        self.set_zoom(zoom, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(cx);
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height()).y;
        if delta != px(0.) {
            cx.stop_propagation();
            self.set_zoom(self.zoom + f32::from(delta).signum() * ZOOM_STEP * 2., cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.panned = false;
        if self.zoom > MIN_ZOOM {
            self.drag = Some(Drag {
                start: event.position - self.offset,
                origin: event.position,
            });
            cx.notify();
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else {
            return;
        };
        if !event.dragging() {
            self.drag = None;
            cx.notify();
            return;
        }
        let travel = event.position - drag.origin;
        if f32::from(travel.x).hypot(f32::from(travel.y)) > DRAG_SLOP {
            self.panned = true;
        }
        self.offset = event.position - drag.start;
        cx.notify();
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn stage_click(&mut self, event: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.click_count() >= 2 {
            self.toggle_zoom(cx);
        } else if !std::mem::take(&mut self.panned) {
            self.close(cx);
        }
    }

    fn image_click(&mut self, event: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if event.click_count() >= 2 {
            self.toggle_zoom(cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let (sent, name) = (self.sent.clone(), self.label.to_string());
        save(sent, name, window, cx, |this: &mut Self, cx| {
            this.saving = false;
            cx.notify();
        });
    }

    fn render_image(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size();
        let muted = cx.theme().muted_foreground;
        let natural = self
            .sent
            .image(window, cx)
            .map(|image| image.map(|image| image.size(0)));
        match natural {
            Some(Some(natural)) => {
                let (width, height) = (natural.width.0 as f32, natural.height.0 as f32);
                let fit = 1f32
                    .min(FIT_WIDTH * f32::from(viewport.width) / width.max(1.))
                    .min(FIT_HEIGHT * f32::from(viewport.height) / height.max(1.));
                let scale = fit * self.zoom;
                div()
                    .id("transcript-lightbox-image")
                    .test_support()
                    .role(Role::Image)
                    .aria_label(self.label.clone())
                    .flex_none()
                    .relative()
                    .left(self.offset.x)
                    .top(self.offset.y)
                    .w(px(width * scale))
                    .h(px(height * scale))
                    .on_click(cx.listener(Self::image_click))
                    .child(img(self.sent.source()).size_full())
                    .into_any_element()
            }
            Some(None) => div()
                .id("transcript-lightbox-image")
                .test_support()
                .role(Role::Image)
                .aria_label(shared(t!("transcript.unavailable_image")))
                .text_color(muted)
                .child(lucide("image").size(px(24.)))
                .into_any_element(),
            None => crate::spinner::spinner(px(24.))
                .text_color(muted)
                .into_any_element(),
        }
    }

    fn render_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = AppColors::of(cx);
        let theme = cx.theme();
        let percent = (self.zoom * 100.).round() as u32;
        l10n::row(cx)
            .occlude()
            .items_center()
            .gap_1()
            .p_1()
            .rounded_full()
            .bg(colors.lightbox_chrome)
            .border_1()
            .border_color(colors.lightbox_ring)
            .shadow_sm()
            .child(
                Button::new("transcript-lightbox-zoom-out")
                    .ghost()
                    .small()
                    .icon(lucide("zoom-out"))
                    .accessibility_label(shared(t!("transcript.zoom_out")))
                    .disabled(self.zoom <= MIN_ZOOM)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_zoom(this.zoom - ZOOM_STEP * 2., cx)),
                    ),
            )
            .child(
                div()
                    .id("transcript-lightbox-reset")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(shared(t!("transcript.reset_zoom")))
                    .min_w(px(28.))
                    .px_1()
                    .cursor_pointer()
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .hover(|style| style.text_color(theme.foreground))
                    .child(shared(t!("transcript.zoom_percent", percent = percent)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.offset = Point::default();
                        this.set_zoom(MIN_ZOOM, cx);
                    })),
            )
            .child(
                Button::new("transcript-lightbox-zoom-in")
                    .ghost()
                    .small()
                    .icon(lucide("zoom-in"))
                    .accessibility_label(shared(t!("transcript.zoom_in")))
                    .disabled(self.zoom >= MAX_ZOOM)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_zoom(this.zoom + ZOOM_STEP * 2., cx)),
                    ),
            )
            .child(
                Button::new("transcript-lightbox-download")
                    .ghost()
                    .small()
                    .icon(lucide("download"))
                    .accessibility_label(shared(t!("transcript.download_image", name = self.label)))
                    .tooltip(shared(t!("transcript.download")))
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

impl Render for Lightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let colors = AppColors::of(cx);
        let zoomed = self.zoom > MIN_ZOOM;
        let cursor = match (zoomed, self.drag.is_some()) {
            (true, true) => CursorStyle::ClosedHand,
            (true, false) => CursorStyle::OpenHand,
            _ => CursorStyle::Arrow,
        };
        let image = self.render_image(window, cx);
        let stage = div()
            .id("transcript-lightbox-stage")
            .test_support()
            .absolute()
            .top_0()
            .inset_s(px(0.), cx)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .cursor(cursor)
            .on_scroll(cx.listener(Self::wheel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.mouse_up(cx)),
            )
            .on_click(cx.listener(Self::stage_click))
            .child(image);
        let pill = l10n::row(cx)
            .absolute()
            .bottom(px(EDGE))
            .inset_s(px(0.), cx)
            .w_full()
            .justify_center()
            .child(self.render_pill(cx));
        let close = div()
            .absolute()
            .top(px(EDGE))
            .inset_e(px(EDGE), cx)
            .occlude()
            .rounded_md()
            .bg(colors.lightbox_close)
            .hover(|style| style.bg(colors.lightbox_chrome_hover))
            .child(
                Button::new("transcript-lightbox-close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .accessibility_label(shared(t!("transcript.close")))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("transcript-lightbox")
                    .test_support()
                    .role(Role::Dialog)
                    .aria_label(self.label.clone())
                    .occlude()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .relative()
                    .w(viewport.width)
                    .h(viewport.height)
                    .bg(colors.lightbox_backdrop)
                    .child(stage)
                    .child(pill)
                    .child(close),
            ),
        )
        .with_priority(3)
    }
}

/// Saves `sent` where the viewer picks, under `name` unless they change
/// it, then calls `done` on `this` (`downloadImage`, `useFileContent.ts`).
pub fn save<T: 'static>(
    sent: Sent,
    name: String,
    window: &mut Window,
    cx: &mut Context<T>,
    done: impl FnOnce(&mut T, &mut Context<T>) + 'static,
) {
    let directory = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(PathBuf::from))
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned()))
        .unwrap_or_default();
    let picked = cx.prompt_for_new_path(&directory, Some(&name));
    cx.spawn_in(window, async move |this, cx| {
        let saved = match picked.await {
            Ok(Ok(Some(path))) => {
                let written = cx
                    .background_spawn(async move {
                        let bytes = sent.bytes()?;
                        std::fs::write(&path, bytes).ok()
                    })
                    .await;
                Some(written.is_some())
            }
            _ => None,
        };
        this.update_in(cx, |this, window, cx| {
            if saved == Some(false) {
                window.push_notification(shared(t!("transcript.image_download_failed")), cx);
            }
            done(this, cx);
        })
        .ok();
    })
    .detach();
}
