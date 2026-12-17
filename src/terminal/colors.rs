//! A cell's colours as the official xterm draws them: the theme's palette,
//! bold in bright colours, dim at half strength, and a foreground lifted to
//! a 4.5:1 contrast with its background (`TerminalSession.ts:741-755`).

use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui_kit::{Hsla, Rgba};

use super::emulator::{Palette, Style, indexed_default};
use crate::theme::TerminalColors;

/// xterm.js's `minimumContrastRatio`.
pub const MINIMUM_CONTRAST: f32 = 4.5;

/// A run's foreground and, when it is not the pane's, its background.
pub fn resolve(style: &Style, colors: &TerminalColors) -> (Hsla, Option<Hsla>) {
    let bright = |color: Color| match color {
        Color::Named(named) if style.bold && (named as usize) < 8 => {
            Color::Indexed(named as u8 + 8)
        }
        Color::Indexed(index) if style.bold && index < 8 => Color::Indexed(index + 8),
        other => other,
    };
    let mut foreground = color(bright(style.foreground), colors, true);
    let mut background = match style.background {
        Color::Named(NamedColor::Background) => None,
        other => Some(color(other, colors, false)),
    };
    if style.inverse {
        let swapped = background.unwrap_or(colors.background);
        background = Some(foreground);
        foreground = swapped;
    }
    let under = background.unwrap_or(colors.background);
    foreground = with_contrast(foreground, under);
    if style.dim {
        foreground = foreground.opacity(0.5);
    }
    if style.hidden {
        foreground = foreground.opacity(0.);
    }
    (foreground, background)
}

/// `color` in the theme's palette; the default slot is the foreground for
/// text and the background for a cell's fill.
pub fn color(color: Color, colors: &TerminalColors, text: bool) -> Hsla {
    match color {
        Color::Spec(rgb) => hsla(rgb),
        Color::Indexed(index) if index < 16 => colors.ansi[index as usize],
        Color::Indexed(index) => hsla(indexed_default(index as usize)),
        Color::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                colors.foreground
            }
            NamedColor::Background => colors.background,
            NamedColor::Cursor => colors.cursor,
            named if (named as usize) < 16 => colors.ansi[named as usize],
            named => {
                let index = (named as usize).saturating_sub(NamedColor::DimBlack as usize);
                colors.ansi.get(index).copied().unwrap_or(if text {
                    colors.foreground
                } else {
                    colors.background
                })
            }
        },
    }
}

/// The palette the terminal answers colour queries with.
pub fn palette(colors: &TerminalColors) -> Palette {
    let mut entries: Vec<Rgb> = (0..256)
        .map(|index| {
            if index < 16 {
                rgb(colors.ansi[index])
            } else {
                indexed_default(index)
            }
        })
        .collect();
    entries.extend([
        rgb(colors.foreground),
        rgb(colors.background),
        rgb(colors.cursor),
    ]);
    Palette(entries)
}

fn hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

fn rgb(color: Hsla) -> Rgb {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    Rgb {
        r: channel(rgba.r),
        g: channel(rgba.g),
        b: channel(rgba.b),
    }
}

/// `foreground`, lightened or darkened in steps until it reaches
/// [`MINIMUM_CONTRAST`] against `background`, as far as it can.
pub fn with_contrast(foreground: Hsla, background: Hsla) -> Hsla {
    if contrast(foreground, background) >= MINIMUM_CONTRAST {
        return foreground;
    }
    let darker = luminance(background) > 0.5;
    let mut adjusted = foreground;
    for _ in 0..20 {
        adjusted.l = if darker {
            (adjusted.l - 0.05).max(0.)
        } else {
            (adjusted.l + 0.05).min(1.)
        };
        if contrast(adjusted, background) >= MINIMUM_CONTRAST {
            break;
        }
    }
    adjusted
}

/// The WCAG contrast ratio of two colours.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    let (light, dark) = if a > b { (a, b) } else { (b, a) };
    (light + 0.05) / (dark + 0.05)
}

fn luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    let linear = |value: f32| {
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgba.r) + 0.7152 * linear(rgba.g) + 0.0722 * linear(rgba.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors() -> TerminalColors {
        let white: Hsla = Rgba {
            r: 1.,
            g: 1.,
            b: 1.,
            a: 1.,
        }
        .into();
        let near_white: Hsla = Rgba {
            r: 0.894,
            g: 0.894,
            b: 0.906,
            a: 1.,
        }
        .into();
        let dark: Hsla = Rgba {
            r: 0.094,
            g: 0.094,
            b: 0.106,
            a: 1.,
        }
        .into();
        let mut ansi = [dark; 16];
        ansi[1] = Rgba {
            r: 0.8,
            g: 0.,
            b: 0.,
            a: 1.,
        }
        .into();
        ansi[9] = Rgba {
            r: 0.937,
            g: 0.161,
            b: 0.161,
            a: 1.,
        }
        .into();
        ansi[8] = near_white;
        TerminalColors {
            background: white,
            foreground: dark,
            cursor: dark,
            selection: dark,
            ansi,
        }
    }

    fn style(foreground: Color) -> Style {
        Style {
            foreground,
            background: Color::Named(NamedColor::Background),
            bold: false,
            italic: false,
            dim: false,
            underline: false,
            strikeout: false,
            inverse: false,
            hidden: false,
            wide: false,
        }
    }

    #[test]
    fn bold_draws_the_first_eight_colours_bright() {
        let colors = colors();
        let mut bold = style(Color::Named(NamedColor::Red));
        bold.bold = true;
        let (bright, _) = resolve(&bold, &colors);
        let (plain, _) = resolve(&style(Color::Named(NamedColor::Red)), &colors);
        assert_ne!(bright, plain);
    }

    #[test]
    fn faint_text_is_lifted_to_the_minimum_contrast() {
        let colors = colors();
        let (foreground, background) = resolve(&style(Color::Indexed(8)), &colors);
        assert!(background.is_none());
        assert!(contrast(foreground, colors.background) >= MINIMUM_CONTRAST - 0.01);
    }

    #[test]
    fn inverse_swaps_the_colours() {
        let colors = colors();
        let mut inverse = style(Color::Named(NamedColor::Foreground));
        inverse.inverse = true;
        let (foreground, background) = resolve(&inverse, &colors);
        assert_eq!(background, Some(colors.foreground));
        assert_eq!(foreground, colors.background);
    }
}
