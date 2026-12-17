//! The official Omnigent v0.24.0 palettes as GPUI Kit themes. Every colour
//! value lives in `themes/omnigent.json`; views read them through
//! `cx.theme()`.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeSet};
use gpui_kit::{App, Global, Hsla, Rgba, Window};
use serde::Deserialize;

use crate::settings::ThemeChoice;

const THEMES: &str = include_str!("../themes/omnigent.json");

/// Which official palette paints the window. The official app shows its
/// Connect page from the Electron setup page, whose stylesheet has its own
/// tokens, and everything after it from the web UI's palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Palette {
    /// The Electron setup page (`electron/setup/index.html`).
    Connect,
    /// The web UI (`themePalettes.generated.css`, default palette).
    Shell,
}

impl Palette {
    pub fn theme_name(self, mode: ThemeMode) -> &'static str {
        match (self, mode.is_dark()) {
            (Self::Connect, false) => "Omnigent Connect Light",
            (Self::Connect, true) => "Omnigent Connect Dark",
            (Self::Shell, false) => "Omnigent Light",
            (Self::Shell, true) => "Omnigent Dark",
        }
    }
}

fn config(palette: Palette, mode: ThemeMode) -> Rc<ThemeConfig> {
    let name = palette.theme_name(mode);
    let set: ThemeSet = serde_json::from_str(THEMES).expect("themes/omnigent.json parses");
    let config = set
        .themes
        .into_iter()
        .find(|theme| theme.name == name)
        .unwrap_or_else(|| panic!("themes/omnigent.json has {name}"));
    Rc::new(config)
}

/// The shell's colours GPUI Kit's theme has no slot for, from each theme's
/// `app` object in `themes/omnigent.json`: the sidebar's edge
/// (`--sidebar-edge-border`, `--sidebar-edge-shadow`), the dark sidebar's
/// wash and sheen (`--sidebar-surface-image`, `index.css:340-342`), the
/// Settings cards and active nav row, and the menus' surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppColors {
    /// The image preview's dimmed stage (`bg-black/80`, `ImageLightbox.tsx`).
    pub lightbox_backdrop: Hsla,
    /// The preview's zoom pill (`bg-background/80`), and hovered (`/90`).
    pub lightbox_chrome: Hsla,
    pub lightbox_chrome_hover: Hsla,
    /// The preview's close button (`bg-background/70`).
    pub lightbox_close: Hsla,
    /// The pill's ring (`ring-foreground/10`).
    pub lightbox_ring: Hsla,
    pub sidebar_edge: Hsla,
    pub sidebar_edge_shadow: Hsla,
    pub sidebar_wash: Hsla,
    pub sidebar_sheen: Hsla,
    /// A Settings group's card (`bg-card`, `index.css:348-353`).
    pub settings_card: Hsla,
    pub settings_card_border: Hsla,
    /// A Settings row's outline button (`bg-background`, dark `bg-input`).
    pub settings_button: Hsla,
    /// The selected Settings nav row (`--sidebar-active-bg`, primary at 12%).
    pub settings_nav_active: Hsla,
    /// Menus and the search palette (`.menu-surface`, `index.css:1617-1627`).
    pub menu_surface: Hsla,
    pub menu_border: Hsla,
    /// The menus' shadow (`shadow-menu`, `rgb(0 0 0 / .16)`).
    pub menu_shadow: Hsla,
    /// The search palette's field (`bg-input/30 border-input/30`, dark
    /// `bg-input`).
    pub field: Hsla,
    pub field_border: Hsla,
    /// The search palette's hint: the browser's `::placeholder`
    /// (`currentcolor` at 50%) over `text-popover-foreground`.
    pub field_placeholder: Hsla,
    /// The selected row: 12% of the brand pink under pink text
    /// (`--sidebar-active`, `--sidebar-active-foreground`,
    /// `themePalettes.generated.css:39-40`, `:81-82`).
    pub sidebar_active: Hsla,
    pub sidebar_active_foreground: Hsla,
    /// The brand accent, the unread dot's fill (`--brand-accent`,
    /// `themePalettes.generated.css:30`, `:72`).
    pub brand_accent: Hsla,
    /// A live session's blue, the Agents graph's quiet status dot
    /// (`--session-active`, `index.css:311`, `:381`).
    pub session_active: Hsla,
    /// The session header's glass with its blur drawn as GPUI can: the
    /// official tint over the surface under it, from the start corner to
    /// 60% (`.session-header-glass::before`, `index.css:1059-1083`; DESIGN.md
    /// "GPUI mapping", `backdrop-filter` row).
    pub header_glass: Hsla,
    pub header_glass_end: Hsla,
    /// The composer's card (`.composer-reference-surface`, `index.css:564-574`)
    /// and the workspace strip above it (`--composer-header-bg`,
    /// `.composer-context-bar`, `index.css:202`, `:343`, `:770-781`); a
    /// half-pixel border is one pixel of the colour it shows.
    pub composer_surface: Hsla,
    pub composer_border: Hsla,
    pub composer_strip: Hsla,
    pub composer_strip_border: Hsla,
    /// The composer's add menu (`.composer-add-menu`, `index.css:412-428`),
    /// in dark mode the opaque stand-in for its blurred glass (DESIGN.md
    /// "GPUI mapping", `backdrop-filter` row).
    pub composer_menu: Hsla,
    pub composer_menu_border: Hsla,
    /// The shadow under a draft file's remove button (`shadow-sm`,
    /// `ComposerAttachments.tsx:184`).
    pub composer_remove_shadow: Hsla,
    /// The mark the agent picker draws for Polly and Debby, the agents the
    /// server bundles (`ComposerAgentIcon`, `fill="#FF3621"`).
    pub agent_bundle_mark: Hsla,
    /// The file drop cue: the veil over the pane (`bg-background/60`) and
    /// its label's pill (`bg-card`, `FileDropOverlay.tsx:16-22`).
    pub drop_veil: Hsla,
    pub drop_label: Hsla,
    /// The drop label pill's shadow (`shadow-composer`,
    /// `FileDropOverlay.tsx:19`).
    pub drop_label_shadow: Hsla,
    /// The application menu bar: neutral OS chrome above the page, as the
    /// official Linux window draws Electron's native menu bar.
    pub menu_bar: Hsla,
    pub menu_bar_foreground: Hsla,
    pub menu_bar_border: Hsla,
    pub menu_bar_muted: Hsla,
    pub menu_bar_hover: Hsla,
    pub menu_bar_menu: Hsla,
    /// About Omnigent, from the official About window's own tokens
    /// (`electron/about/index.html`, `:root`).
    pub about_background: Hsla,
    pub about_aside: Hsla,
    pub about_foreground: Hsla,
    pub about_muted: Hsla,
    pub about_border: Hsla,
    /// A card in the transcript, such as a tool approval (`Alert`: `bg-card`
    /// with its border), the quieter border of an answered one
    /// (`border-muted`), and the border of its outline button (`border-input`,
    /// none in dark where the button is the `bg-input` fill alone).
    pub card: Hsla,
    pub card_border: Hsla,
    pub card_border_muted: Hsla,
    pub card_button_border: Hsla,
    /// Inline code in messages (`--code-bg`, `index.css:22`, `:64`).
    pub code_background: Hsla,
    /// Code where no highlight colours it: the GitHub light and dark
    /// themes' foreground. The kit's highlight style does not read
    /// `editor.foreground` from a theme file.
    pub code_foreground: Hsla,
    /// A task item's read-only box, as Chromium draws a disabled checkbox
    /// (`official-markdown-1-*.png`): its fill and border, and checked,
    /// its fill, border and check.
    pub task_box: Hsla,
    pub task_border: Hsla,
    pub task_checked: Hsla,
    pub task_checked_border: Hsla,
    pub task_check: Hsla,
    /// A question form's radio and checkbox, as Chromium draws them
    /// (`ar-s01-*__design__*.png`, `official-question-step2-multi__light.png`):
    /// the ring of an unchecked one, its fill (also the gap around a
    /// checked radio's dot and a checked box's tick), and the accent of a
    /// checked one.
    pub choice_border: Hsla,
    pub choice_fill: Hsla,
    pub choice_accent: Hsla,
    /// The Chat/Terminal switch: its trough, and its pressed segment's
    /// fill, border and `shadow-sm` (`--segmented-*`, `index.css:355-357`;
    /// `ViewModeToggle.tsx:136-146`).
    pub segmented_trough: Hsla,
    pub segmented_active: Hsla,
    pub segmented_active_border: Hsla,
    pub segmented_active_shadow: Hsla,
    /// The agent terminal's colours (`terminalTheme`, `TerminalSession.ts:48-76`).
    pub terminal: TerminalColors,
}

/// The agent terminal's palette: xterm.js's defaults with the official
/// overrides for black, bright black and, in light, white and bright white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
    pub ansi: [Hsla; 16],
}

struct ShellColors {
    light: AppColors,
    dark: AppColors,
}

impl Global for ShellColors {}

#[derive(Deserialize)]
struct AppThemeSet {
    themes: Vec<AppTheme>,
}

#[derive(Deserialize)]
struct AppTheme {
    name: String,
    #[serde(default)]
    app: HashMap<String, String>,
}

fn app_colors(mode: ThemeMode) -> AppColors {
    let name = Palette::Shell.theme_name(mode);
    let set: AppThemeSet = serde_json::from_str(THEMES).expect("themes/omnigent.json parses");
    let theme = set
        .themes
        .into_iter()
        .find(|theme| theme.name == name)
        .unwrap_or_else(|| panic!("themes/omnigent.json has {name}"));
    let color = |key: &str| -> Hsla {
        let hex = theme
            .app
            .get(key)
            .unwrap_or_else(|| panic!("{name} has app.{key}"));
        Rgba::try_from(hex.as_str())
            .unwrap_or_else(|_| panic!("{name} app.{key} is a colour"))
            .into()
    };
    AppColors {
        lightbox_backdrop: color("lightbox.backdrop"),
        lightbox_chrome: color("lightbox.chrome"),
        lightbox_chrome_hover: color("lightbox.chrome_hover"),
        lightbox_close: color("lightbox.close"),
        lightbox_ring: color("lightbox.ring"),
        sidebar_edge: color("sidebar.edge"),
        sidebar_edge_shadow: color("sidebar.edge_shadow"),
        sidebar_wash: color("sidebar.wash"),
        sidebar_sheen: color("sidebar.sheen"),
        settings_card: color("settings.card"),
        settings_card_border: color("settings.card_border"),
        settings_button: color("settings.button"),
        settings_nav_active: color("settings.nav_active"),
        menu_surface: color("menu.surface"),
        menu_border: color("menu.border"),
        menu_shadow: color("menu.shadow"),
        field: color("field.background"),
        field_border: color("field.border"),
        field_placeholder: color("field.placeholder"),
        sidebar_active: color("sidebar.active"),
        sidebar_active_foreground: color("sidebar.active_foreground"),
        brand_accent: color("brand.accent"),
        session_active: color("session.active"),
        header_glass: color("header.glass"),
        header_glass_end: color("header.glass_end"),
        composer_surface: color("composer.surface"),
        composer_border: color("composer.border"),
        composer_strip: color("composer.strip"),
        composer_strip_border: color("composer.strip_border"),
        composer_menu: color("composer.menu"),
        composer_menu_border: color("composer.menu_border"),
        composer_remove_shadow: color("composer.remove_shadow"),
        agent_bundle_mark: color("agent.bundle_mark"),
        drop_veil: color("drop.veil"),
        drop_label: color("drop.label"),
        drop_label_shadow: color("drop.label_shadow"),
        menu_bar: color("menu_bar.background"),
        menu_bar_foreground: color("menu_bar.foreground"),
        menu_bar_border: color("menu_bar.border"),
        menu_bar_muted: color("menu_bar.muted"),
        menu_bar_hover: color("menu_bar.hover"),
        menu_bar_menu: color("menu_bar.menu"),
        about_background: color("about.background"),
        about_aside: color("about.aside"),
        about_foreground: color("about.foreground"),
        about_muted: color("about.muted"),
        about_border: color("about.border"),
        card: color("card.background"),
        card_border: color("card.border"),
        card_border_muted: color("card.border_muted"),
        card_button_border: color("card.button_border"),
        code_background: color("code.background"),
        code_foreground: color("code.foreground"),
        task_box: color("task.box"),
        task_border: color("task.border"),
        task_checked: color("task.checked"),
        task_checked_border: color("task.checked_border"),
        task_check: color("task.check"),
        choice_border: color("choice.border"),
        choice_fill: color("choice.fill"),
        choice_accent: color("choice.accent"),
        segmented_trough: color("segmented.trough"),
        segmented_active: color("segmented.active"),
        segmented_active_border: color("segmented.active_border"),
        segmented_active_shadow: color("segmented.active_shadow"),
        terminal: TerminalColors {
            background: color("terminal.background"),
            foreground: color("terminal.foreground"),
            cursor: color("terminal.cursor"),
            selection: color("terminal.selection"),
            ansi: std::array::from_fn(|index| color(&format!("terminal.ansi.{index}"))),
        },
    }
}

impl AppColors {
    /// The colours of the shell's light or dark theme, whichever is showing.
    pub fn of_mode(dark: bool, cx: &App) -> Self {
        match (cx.try_global::<ShellColors>(), dark) {
            (Some(colors), true) => colors.dark,
            (Some(colors), false) => colors.light,
            (None, true) => app_colors(ThemeMode::Dark),
            (None, false) => app_colors(ThemeMode::Light),
        }
    }

    /// The colours of the shell's current light or dark theme.
    pub fn of(cx: &App) -> Self {
        if !cx.has_global::<ShellColors>() {
            return if cx.theme().is_dark() {
                app_colors(ThemeMode::Dark)
            } else {
                app_colors(ThemeMode::Light)
            };
        }
        let colors = cx.global::<ShellColors>();
        if cx.theme().is_dark() {
            colors.dark
        } else {
            colors.light
        }
    }
}

/// Paints every window with `palette` in the light or dark mode `choice`
/// resolves to.
pub fn apply(choice: ThemeChoice, palette: Palette, window: Option<&mut Window>, cx: &mut App) {
    if !cx.has_global::<ShellColors>() {
        cx.set_global(ShellColors {
            light: app_colors(ThemeMode::Light),
            dark: app_colors(ThemeMode::Dark),
        });
    }
    let theme = Theme::global_mut(cx);
    theme.light_theme = config(palette, ThemeMode::Light);
    theme.dark_theme = config(palette, ThemeMode::Dark);
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(window, cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    if palette == Palette::Shell {
        paint_menus(cx);
    }
}

/// GPUI Kit draws its menus from the theme's `popover` colour and its
/// tooltips and notifications from the `popover` token. The official app
/// paints its menus from `.menu-surface` and its tooltips from
/// `--popover`, so only the colour takes the menu surface: an edit through
/// [`Theme::global_mut`] leaves the token as the theme file set it.
fn paint_menus(cx: &mut App) {
    let surface = AppColors::of(cx).menu_surface;
    Theme::global_mut(cx).popover = surface;
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeMode;

    use super::{Palette, app_colors, config};

    #[test]
    fn theme_every_palette_has_a_light_and_a_dark_theme() {
        for palette in [Palette::Connect, Palette::Shell] {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let theme = config(palette, mode);
                assert_eq!(theme.mode, mode, "{}", theme.name);
                assert_eq!(theme.radius, Some(8), "{}", theme.name);
            }
        }
    }

    #[test]
    fn theme_the_shell_has_its_sidebar_and_settings_colours_in_both_modes() {
        let (light, dark) = (app_colors(ThemeMode::Light), app_colors(ThemeMode::Dark));
        assert_eq!(light.sidebar_wash.a, 0.);
        assert!(dark.sidebar_wash.a > 0.);
        assert!(dark.sidebar_edge.a > 0.);
        for colors in [light, dark] {
            assert!(colors.settings_card_border.a > 0.);
            assert!(colors.settings_nav_active.a > 0. && colors.settings_nav_active.a < 1.);
            assert_eq!(colors.menu_surface.a, 1.);
        }
    }

    #[test]
    fn theme_the_shell_highlights_every_token_family() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = config(Palette::Shell, mode);
            let highlight = theme.highlight.as_ref().expect("a highlight section");
            for name in ["keyword", "string", "comment", "function", "number"] {
                assert!(highlight.syntax.style(name).is_some(), "{mode:?} {name}");
            }
        }
    }

    #[test]
    fn theme_the_palette_hint_is_half_the_popover_text_in_both_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let hint = app_colors(mode).field_placeholder;
            assert!((hint.a - 0.5).abs() < 0.01, "{mode:?}");
        }
    }
}
