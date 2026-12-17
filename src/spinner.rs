//! The spinning loader (`Loader2Icon` with `animate-spin`).
//!
//! The kit's `Spinner` re-renders its view on every frame, which redraws the
//! whole window at the display's rate while any loader shows. This one turns
//! in the scene the window already has, so no view renders again, and the
//! window presents the turn at most [`MAX_FPS`] times a second.

use std::time::Duration;

use gpui_kit::{Pixels, Styled as _, Svg, TimedTransformation, Transformation, svg};

/// One turn a second, linearly, as Tailwind's `animate-spin`.
pub const PERIOD: Duration = Duration::from_secs(1);

/// The most frames a second a window presents while only loaders move.
pub const MAX_FPS: f32 = 30.;

/// A `size` loader drawn in the text colour it inherits; set one with
/// `text_color`.
pub fn spinner(size: Pixels) -> Svg {
    svg()
        .path("icons/loader-circle.svg")
        .size(size)
        .flex_none()
        .with_timed_transformation(
            TimedTransformation::rotation(PERIOD, Transformation::default()).with_max_fps(MAX_FPS),
        )
}
