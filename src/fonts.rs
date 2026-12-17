//! The UI family's heavier weights on Linux.
//!
//! The official UI draws in the desktop's font, Adwaita Sans on GNOME, with
//! headings and bold Markdown at 600 and 700. Adwaita Sans ships as one
//! variable font, and GPUI on Linux draws every weight of a variable font
//! at its default instance (DESIGN.md, GPUI mapping, weights row). Static
//! 600 and 700 instances (OFL, `assets/fonts/adwaita-sans/LICENSE`) are
//! added to the family when the desktop has it, so those weights draw
//! heavier while 450 and 500 still match the installed face first.

use gpui_kit::App;

/// The family the static instances belong to.
pub const FAMILY: &str = "Adwaita Sans";

#[cfg(target_os = "linux")]
const FACES: [&[u8]; 2] = [
    include_bytes!("../assets/fonts/adwaita-sans/AdwaitaSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/adwaita-sans/AdwaitaSans-Bold.ttf"),
];

/// Adds the static weights when the installed fonts include the family.
pub fn load(cx: &mut App) {
    #[cfg(target_os = "linux")]
    {
        let text_system = cx.text_system();
        if !text_system
            .all_font_names()
            .iter()
            .any(|name| name == FAMILY)
        {
            return;
        }
        let faces = FACES
            .iter()
            .map(|face| std::borrow::Cow::Borrowed(*face))
            .collect();
        // Without them the weights draw at the installed face, as before.
        let _ = text_system.add_fonts(faces);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cx;
}
