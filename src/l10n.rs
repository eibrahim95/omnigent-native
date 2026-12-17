use gpui_kit::base::{LayoutDirection, LogicalStyledExt as _};
use gpui_kit::component::{IconName, h_flex, set_locale};
use gpui_kit::{App, Div, Styled};

/// One supported language. Add a language by adding a row to [`LANGUAGES`]
/// and a `locales/<code>.yml` file with every key `locales/en.yml` has, and
/// list that file with `include_str!` next to `i18n!` in `src/lib.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    code: &'static str,
    name: &'static str,
    direction: Direction,
}

pub const ENGLISH: Language = Language::new("en", "English", Direction::Ltr);
pub const ARABIC: Language = Language::new("ar", "العربية", Direction::Rtl);

/// Every language the app ships, in the order the language menu lists them.
pub const LANGUAGES: &[Language] = &[ENGLISH, ARABIC];
pub const DEFAULT_LANGUAGE: Language = ENGLISH;

impl Language {
    pub const fn new(code: &'static str, name: &'static str, direction: Direction) -> Self {
        Self {
            code,
            name,
            direction,
        }
    }

    /// The BCP 47 tag, also the name of its file in `locales/`.
    pub fn code(self) -> &'static str {
        self.code
    }

    /// The language's name in that language, as the language menu shows it.
    pub fn name(self) -> &'static str {
        self.name
    }

    pub fn direction(self) -> Direction {
        self.direction
    }

    /// Matches a stored code or an OS locale such as `ar_EG.UTF-8` or
    /// `pt-PT`: the exact tag first, then the first language that shares its
    /// primary subtag.
    pub fn from_code(code: &str) -> Option<Self> {
        let tag = code
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('_', "-");
        let primary = |tag: &str| {
            tag.split('-')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        LANGUAGES
            .iter()
            .find(|language| language.code.eq_ignore_ascii_case(&tag))
            .or_else(|| {
                LANGUAGES
                    .iter()
                    .find(|language| primary(language.code) == primary(&tag))
            })
            .copied()
    }

    pub fn initial(stored: Option<&str>, system: Option<&str>) -> Self {
        stored
            .and_then(Self::from_code)
            .or_else(|| system.and_then(Self::from_code))
            .unwrap_or(DEFAULT_LANGUAGE)
    }

    pub fn current() -> Self {
        Self::from_code(&gpui_kit::component::locale()).unwrap_or(DEFAULT_LANGUAGE)
    }

    /// Makes this the language for strings and for the layout direction of
    /// the app and of every GPUI Kit component, and redraws every window.
    pub fn apply(self, cx: &mut App) {
        set_locale(self.code);
        self.direction.layout().set_global(cx);
        cx.refresh_windows();
    }
}

pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// The reading direction of a language. GPUI Kit mirrors its own components
/// from one global direction, which [`Language::apply`] sets; the helpers
/// below read that same global, so the app and the kit always agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
}

impl Direction {
    pub fn layout(self) -> LayoutDirection {
        match self {
            Self::Ltr => LayoutDirection::Ltr,
            Self::Rtl => LayoutDirection::Rtl,
        }
    }
}

pub fn is_rtl(cx: &App) -> bool {
    LayoutDirection::global(cx).is_rtl()
}

/// A horizontal row that starts at the reading start edge.
pub fn row(cx: &App) -> Div {
    h_flex().flex_row_dir(cx)
}

/// Aligns a column's children to the reading start edge.
pub fn align_start<E: Styled>(element: E, cx: &App) -> E {
    if is_rtl(cx) {
        element.items_end()
    } else {
        element.items_start()
    }
}

pub fn forward_icon(cx: &App) -> IconName {
    if is_rtl(cx) {
        IconName::ChevronLeft
    } else {
        IconName::ChevronRight
    }
}

/// The arrow of a Back button, pointing to the reading start edge.
pub fn back_arrow(cx: &App) -> IconName {
    if is_rtl(cx) {
        IconName::ArrowRight
    } else {
        IconName::ArrowLeft
    }
}

pub fn back_icon(cx: &App) -> IconName {
    if is_rtl(cx) {
        IconName::ChevronRight
    } else {
        IconName::ChevronLeft
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{ARABIC, DEFAULT_LANGUAGE, Direction, ENGLISH, LANGUAGES, Language};

    const COMPONENT_NAMESPACE: &str = "gpui_component.";
    /// Locales GPUI Kit 0.12 translates itself (`gpui-component/locales/ui.yml`).
    const GPUI_KIT_LOCALES: &[&str] = &["en", "ja", "pt-BR", "ru", "zh-CN", "zh-HK", "zh-TW"];
    /// GPUI Kit strings the app shows, which every other language overrides.
    const COMPONENT_KEYS: &[&str] = &[
        "Input.Cut",
        "Input.Copy",
        "Input.Paste",
        "Input.Select All",
        "Input.Clear",
    ];

    fn keys(locale: &str) -> BTreeSet<String> {
        crate::_rust_i18n_backend()
            .messages_for_locale(locale)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, _)| key.into_owned())
            .collect()
    }

    fn app_keys(locale: &str) -> BTreeSet<String> {
        keys(locale)
            .into_iter()
            .filter(|key| !key.starts_with(COMPONENT_NAMESPACE))
            .collect()
    }

    #[test]
    fn l10n_every_language_has_every_key() {
        let reference = app_keys(DEFAULT_LANGUAGE.code());
        assert!(!reference.is_empty(), "locales/en.yml has app keys");
        for language in LANGUAGES {
            let keys = app_keys(language.code());
            let missing: Vec<_> = reference.difference(&keys).collect();
            let extra: Vec<_> = keys.difference(&reference).collect();
            assert!(missing.is_empty(), "{} lacks {missing:?}", language.code());
            assert!(
                extra.is_empty(),
                "{} has keys en lacks: {extra:?}",
                language.code()
            );
        }
    }

    #[test]
    fn l10n_every_locale_file_is_a_registered_language() {
        let files: BTreeSet<String> = crate::_rust_i18n_available_locales()
            .into_iter()
            .map(|locale| locale.into_owned())
            .collect();
        let registered: BTreeSet<String> = LANGUAGES
            .iter()
            .map(|language| language.code().to_owned())
            .collect();
        assert_eq!(files, registered);
    }

    /// A locale file left out of the `include_str!` list in `src/lib.rs` is
    /// not a tracked input, so sccache would keep its old strings.
    #[test]
    fn l10n_every_locale_file_is_a_tracked_input() {
        let lib = include_str!("lib.rs");
        for language in LANGUAGES {
            let line = format!(
                "const _: &str = include_str!(\"../locales/{}.yml\");",
                language.code()
            );
            assert!(lib.contains(&line), "src/lib.rs lacks `{line}`");
        }
    }

    #[test]
    fn l10n_component_strings_are_translated() {
        for language in LANGUAGES {
            if GPUI_KIT_LOCALES.contains(&language.code()) {
                continue;
            }
            let keys = keys(language.code());
            let missing: Vec<_> = COMPONENT_KEYS
                .iter()
                .filter(|key| !keys.contains(&format!("{COMPONENT_NAMESPACE}{key}")))
                .collect();
            assert!(missing.is_empty(), "{} lacks {missing:?}", language.code());
        }
    }

    /// cosmic-text drops the digits that open a right-to-left line ("3.5 ث"
    /// draws "ث"); a leading right-to-left mark keeps them.
    #[test]
    fn l10n_right_to_left_values_do_not_open_with_a_placeholder() {
        for language in LANGUAGES {
            if language.direction() != Direction::Rtl {
                continue;
            }
            let open: Vec<String> = crate::_rust_i18n_backend()
                .messages_for_locale(language.code())
                .unwrap_or_default()
                .into_iter()
                .filter(|(key, value)| {
                    !key.starts_with(COMPONENT_NAMESPACE) && value.starts_with("%{")
                })
                .map(|(key, _)| key.into_owned())
                .collect();
            assert!(
                open.is_empty(),
                "{} opens with a number: {open:?}",
                language.code()
            );
        }
    }

    #[test]
    fn l10n_codes_are_unique() {
        let codes: BTreeSet<_> = LANGUAGES.iter().map(|language| language.code()).collect();
        assert_eq!(codes.len(), LANGUAGES.len());
    }

    #[test]
    fn l10n_starting_language_prefers_stored_then_system_then_default() {
        assert_eq!(Language::initial(Some("ar"), Some("en-US")), ARABIC);
        assert_eq!(Language::initial(None, Some("ar_EG.UTF-8")), ARABIC);
        assert_eq!(Language::initial(Some("xx"), Some("yy-ZZ")), ENGLISH);
        assert_eq!(Language::initial(None, None), DEFAULT_LANGUAGE);
    }

    #[test]
    fn l10n_arabic_reads_right_to_left() {
        assert_eq!(ARABIC.direction(), Direction::Rtl);
        assert_eq!(ENGLISH.direction(), Direction::Ltr);
    }
}
