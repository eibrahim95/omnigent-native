//! Files bundled into the binary: the official Omnigent brand marks and the
//! Lucide icons GPUI Kit does not embed, on top of GPUI Kit's icons.

use std::borrow::Cow;

use gpui_kit::assets::icon_assets;
use gpui_kit::component::ThemeMode;
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    AppIcons,
    [
        AppWindow,
        Archive,
        ArrowDownAZ,
        ArrowDownUp,
        ArrowDownWideNarrow,
        Ban,
        BellOff,
        CircleAlert,
        CircleCheck,
        CircleDot,
        CirclePause,
        CircleQuestionMark,
        CircleStop,
        Clipboard,
        Clock,
        CodeXml,
        Compass,
        ClockArrowDown,
        CornerDownLeft,
        CornerDownRight,
        CornerLeftUp,
        Database,
        Download,
        FileArchive,
        FileBraces,
        FileCodeCorner,
        FileClock,
        FileDiff,
        FileHeadphone,
        FileImage,
        FileSpreadsheet,
        FileType,
        FileVideoCamera,
        FlaskConical,
        FolderGit2,
        GitBranch,
        GitCommitHorizontal,
        GitFork,
        Hand,
        House,
        Image,
        Link2,
        List,
        LogOut,
        Mail,
        MailOpen,
        Maximize2,
        MessageCircleDashed,
        MessageCirclePlus,
        MessageCircleQuestionMark,
        Minimize2,
        Monitor,
        MonitorCloud,
        PanelLeft,
        PanelLeftOpen,
        Paperclip,
        Pencil,
        Pin,
        Presentation,
        ScanSearch,
        Server,
        Shuffle,
        Split,
        TextWrap,
        Unplug,
        Users,
        WandSparkles,
        WifiOff,
        X,
        ZoomIn,
        ZoomOut
    ]
);

/// Lucide `clipboard`, the official setup page's copy button on each recent
/// server (`electron/setup/index.html:614-617`); the catalog's 1.43.0 shapes
/// are the same as the official inline SVG.
pub const CLIPBOARD: &str = "icons/clipboard.svg";

/// Lucide `house`, the sidebar footer's way home while Settings is open
/// (`shell/SidebarServerPicker.tsx:364-369`).
pub const HOUSE: &str = "icons/house.svg";
/// Lucide `monitor`, the System choice of Settings > Appearance > Mode.
pub const MONITOR: &str = "icons/monitor.svg";
/// Lucide `server`, the Servers entry of the Settings nav.
pub const SERVER: &str = "icons/server.svg";

const CONNECT_LOGO_LIGHT: &str = "brand/omnigents-logo.svg";
const CONNECT_LOGO_DARK: &str = "brand/omnigents-logo-reverse.svg";
/// The sidebar's wordmark, one black path the view tints with the text
/// colour, as the official `dark:invert` does (`shell/Sidebar.tsx:1515`).
pub const WORDMARK: &str = "brand/omnigent-wordmark.svg";
/// Otto, the mascot above the landing's heading (`components/icons/OttoIcon.tsx`).
pub const MASCOT: &str = "brand/otto.svg";
/// The mark of the agents the server bundles, Polly and Debby, in the agent
/// picker (`ComposerAgentIcon.tsx:36-47`).
pub const AGENT_BUNDLE: &str = "brand/agent-bundle.svg";
/// The dark main pane's centre glow (`.dark .app-shell`, `index.css:1115-1122`):
/// the official `omnigent-center-glow.svg` rasterised once by librsvg for a
/// 1440 by 900 window, since GPUI draws no SVG filters or radial gradients.
pub const CENTER_GLOW: &str = "brand/omnigent-center-glow.png";
/// Lucide 1.57.0 `loader-circle` (ISC), the official app's busy spinner.
pub const LOADER_CIRCLE: &str = "icons/loader-circle.svg";
/// Lucide 1.57.0 `circle-alert` (ISC), a failed session's row status.
pub const CIRCLE_ALERT: &str = "icons/circle-alert.svg";
/// Lucide 1.57.0 `square-terminal` (ISC), a row's background-work status,
/// with the 1.5 stroke the official badge draws it at
/// (`SessionStateBadge.tsx`, `strokeWidth={1.5}`).
pub const SQUARE_TERMINAL: &str = "icons/square-terminal.svg";
/// Lucide 1.57.0 `list-filter` (ISC), the official filter button's glyph;
/// GPUI Kit embeds an older drawing with shorter lines.
pub const LIST_FILTER: &str = "icons/list-filter.svg";

/// Lucide 1.57.0 icons (ISC) of the transcript that GPUI Kit does not embed:
/// a shell call and the terminal view (`terminal`), the chat view
/// (`messages-square`), an unfiled session's breadcrumb (`folder-plus`), a
/// call of no known kind (`wrench`), a call that ended with no output
/// (`circle-slash`) and a call of a turn that failed (`circle-x`, the
/// official `XCircleIcon`, `ToolCard.tsx:860-862`).
const TRANSCRIPT_ICONS: &[(&str, &[u8])] = &[
    (
        "icons/terminal.svg",
        include_bytes!("../assets/icons/terminal.svg"),
    ),
    (
        "icons/messages-square.svg",
        include_bytes!("../assets/icons/messages-square.svg"),
    ),
    (
        "icons/folder-plus.svg",
        include_bytes!("../assets/icons/folder-plus.svg"),
    ),
    (
        "icons/wrench.svg",
        include_bytes!("../assets/icons/wrench.svg"),
    ),
    (
        "icons/circle-slash.svg",
        include_bytes!("../assets/icons/circle-slash.svg"),
    ),
    (
        "icons/circle-x.svg",
        include_bytes!("../assets/icons/circle-x.svg"),
    ),
];

/// Lucide 1.57.0 icons (ISC) of the composer that GPUI Kit does not embed:
/// the host (`laptop`), the model chip (`bot`, the official fallback agent
/// icon, `components/agentIcon.ts`), the worktree branch (`git-fork`),
/// Send (`arrow-up`, cropped to the official `viewBox="4 4 16 16"`,
/// `ChatComposer.tsx:763`) and the stop button (`square`, filled as the
/// official `fill-current` draws it, `ChatComposer.tsx:761`).
const COMPOSER_ICONS: &[(&str, &[u8])] = &[
    (
        "icons/laptop.svg",
        include_bytes!("../assets/icons/laptop.svg"),
    ),
    ("icons/bot.svg", include_bytes!("../assets/icons/bot.svg")),
    (
        "icons/git-fork.svg",
        include_bytes!("../assets/icons/git-fork.svg"),
    ),
    (
        "icons/arrow-up.svg",
        include_bytes!("../assets/icons/arrow-up.svg"),
    ),
    (
        "icons/square-filled.svg",
        include_bytes!("../assets/icons/square-filled.svg"),
    ),
];

/// The app's own icon, the one its desktop entry installs, which About
/// Omnigent shows as the official page shows the platform app icon
/// (`electron/about/index.html`, `#app-icon`).
pub const APP_ICON: &str = "app/icon.svg";

const FILES: &[(&str, &[u8])] = &[
    (
        APP_ICON,
        include_bytes!("../packaging/linux/io.github.eibrahim95.omnigent_native.svg"),
    ),
    (
        CONNECT_LOGO_LIGHT,
        include_bytes!("../assets/brand/omnigents-logo.svg"),
    ),
    (
        CONNECT_LOGO_DARK,
        include_bytes!("../assets/brand/omnigents-logo-reverse.svg"),
    ),
    (
        WORDMARK,
        include_bytes!("../assets/brand/omnigent-wordmark.svg"),
    ),
    (MASCOT, include_bytes!("../assets/brand/otto.svg")),
    (
        AGENT_BUNDLE,
        include_bytes!("../assets/brand/agent-bundle.svg"),
    ),
    (
        CENTER_GLOW,
        include_bytes!("../assets/brand/omnigent-center-glow.png"),
    ),
    (
        LOADER_CIRCLE,
        include_bytes!("../assets/icons/loader-circle.svg"),
    ),
    (
        LIST_FILTER,
        include_bytes!("../assets/icons/list-filter.svg"),
    ),
    (
        CIRCLE_ALERT,
        include_bytes!("../assets/icons/circle-alert.svg"),
    ),
    (
        SQUARE_TERMINAL,
        include_bytes!("../assets/icons/square-terminal.svg"),
    ),
];

/// The wordmark's width over its height (its SVG view box is 2880 by 602).
pub const WORDMARK_ASPECT: f32 = 2880. / 602.;

/// The logo's width over its height (its SVG view box is 1734 by 454).
pub const CONNECT_LOGO_ASPECT: f32 = 1734. / 454.;

/// The official app picks the reverse logo for a dark colour scheme
/// (`electron/setup/index.html`, the `<picture>` above the form).
pub fn connect_logo(mode: ThemeMode) -> &'static str {
    if mode.is_dark() {
        CONNECT_LOGO_DARK
    } else {
        CONNECT_LOGO_LIGHT
    }
}

pub struct Assets;

/// The size Otto is drawn at most: above the landing's heading (`h-14`).
pub const MASCOT_SIZE: f32 = 56.;

/// The connect logo's height on the Connect page (80 CSS px,
/// `electron/setup/index.html`).
pub const CONNECT_LOGO_HEIGHT: f32 = 80.;

/// The marks drawn as images, with the largest size each is drawn at.
/// GPUI rasterises an SVG image at its own size, times the window's scale
/// and twice more for smooth edges, and keeps the pixels for the app's
/// life; Otto's 1024 px view box alone came to 2048 px squares of 16 MB.
/// Served at its drawn size, the same drawing rasterises to what the
/// screen shows.
const IMAGE_SIZES: &[(&str, f32, f32)] = &[
    (MASCOT, MASCOT_SIZE, MASCOT_SIZE),
    (
        CONNECT_LOGO_LIGHT,
        CONNECT_LOGO_HEIGHT * CONNECT_LOGO_ASPECT,
        CONNECT_LOGO_HEIGHT,
    ),
    (
        CONNECT_LOGO_DARK,
        CONNECT_LOGO_HEIGHT * CONNECT_LOGO_ASPECT,
        CONNECT_LOGO_HEIGHT,
    ),
];

/// `svg` with its root element's `width` and `height` set to `width` by
/// `height`; its view box, shapes and colours are untouched.
fn sized(svg: &[u8], width: f32, height: f32) -> Vec<u8> {
    let text = String::from_utf8_lossy(svg);
    let Some(start) = text.find("<svg") else {
        return svg.to_vec();
    };
    let Some(end) = text[start..].find('>').map(|end| start + end) else {
        return svg.to_vec();
    };
    let mut root = text[start + 4..end].to_owned();
    for name in [" width=\"", " height=\""] {
        if let Some(at) = root.find(name)
            && let Some(close) = root[at + name.len()..].find('"')
        {
            root.replace_range(at..at + name.len() + close + 1, "");
        }
    }
    format!(
        "{}<svg width=\"{width}\" height=\"{height}\"{root}{}",
        &text[..start],
        &text[end..]
    )
    .into_bytes()
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(&(_, width, height)) = IMAGE_SIZES.iter().find(|(name, ..)| *name == path)
            && let Some((_, bytes)) = FILES.iter().find(|(name, _)| *name == path)
        {
            return Ok(Some(Cow::Owned(sized(bytes, width, height))));
        }
        if let Some((_, bytes)) = FILES
            .iter()
            .chain(TRANSCRIPT_ICONS)
            .chain(COMPOSER_ICONS)
            .find(|(name, _)| *name == path)
        {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        match AppIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut found = gpui_kit::assets::Assets.list(path)?;
        found.extend(AppIcons.list(path)?);
        found.extend(
            FILES
                .iter()
                .chain(TRANSCRIPT_ICONS)
                .chain(COMPOSER_ICONS)
                .filter(|(name, _)| name.starts_with(path))
                .map(|(name, _)| SharedString::from(*name)),
        );
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource as _;
    use gpui_kit::component::ThemeMode;

    use super::{Assets, LIST_FILTER, LOADER_CIRCLE, MASCOT, connect_logo};

    #[test]
    fn otto_is_served_at_the_size_it_is_drawn_with_its_drawing_unchanged() {
        let file = include_str!("../assets/brand/otto.svg");
        let served = Assets.load(MASCOT).expect("loads").expect("bundled");
        let served = String::from_utf8(served.to_vec()).expect("text");
        assert!(
            served.starts_with(r#"<svg width="56" height="56" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024""#),
            "{}",
            &served[..120]
        );
        let body = |svg: &str| svg[svg.find('>').expect("root")..].to_owned();
        assert_eq!(body(&served), body(file));
    }

    #[test]
    fn otto_rasterises_to_the_pixels_a_scaled_window_draws_not_its_view_box() {
        let served = Assets.load(MASCOT).expect("loads").expect("bundled");
        let image = gpui_kit::SvgRenderer::new(std::sync::Arc::new(Assets))
            .render_single_frame(&served, 2.)
            .expect("rasterises");
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (224, 224));
    }

    #[test]
    fn a_connect_logo_s_own_size_gives_way_to_its_drawn_size() {
        let served = Assets
            .load(connect_logo(ThemeMode::Light))
            .expect("loads")
            .expect("bundled");
        let served = String::from_utf8(served.to_vec()).expect("text");
        let root = &served[..served.find('>').expect("root")];
        assert!(root.contains(r#" height="80""#), "{root}");
        assert!(!root.contains(r#"width="1734""#), "{root}");
        assert!(!root.contains(r#"height="454""#), "{root}");
        assert!(root.contains(r#"viewBox="0 0 1734 454""#), "{root}");
    }

    #[test]
    fn assets_serve_a_light_and_a_dark_connect_logo() {
        let light = connect_logo(ThemeMode::Light);
        let dark = connect_logo(ThemeMode::Dark);
        assert_ne!(light, dark);
        for path in [light, dark] {
            let bytes = Assets.load(path).expect("loads").expect("bundled");
            assert!(bytes.starts_with(b"<svg"), "{path} is an SVG");
        }
        assert!(Assets.load("icons/globe.svg").expect("loads").is_some());
    }

    #[test]
    fn assets_serve_the_expand_and_collapse_icons() {
        for path in ["icons/maximize-2.svg", "icons/minimize-2.svg"] {
            let bytes = Assets.load(path).expect("loads").expect("bundled");
            assert!(bytes.starts_with(b"<svg"), "{path} is an SVG");
        }
    }

    #[test]
    fn assets_serve_the_lucide_clipboard_beyond_the_kit_defaults() {
        let bytes = Assets
            .load(super::CLIPBOARD)
            .expect("loads")
            .expect("bundled");
        let svg = String::from_utf8(bytes.to_vec()).expect("text");
        assert!(
            svg.contains(r#"<rect width="8" height="4" x="8" y="2""#),
            "{svg}"
        );
    }

    #[test]
    fn assets_serve_the_settings_icons_beyond_the_kit_defaults() {
        for path in [super::HOUSE, super::MONITOR, super::SERVER] {
            let bytes = Assets.load(path).expect("loads").expect("bundled");
            assert!(bytes.starts_with(b"<svg"), "{path} is an SVG");
        }
    }

    #[test]
    fn assets_serve_the_sidebar_marks_and_icons_beyond_the_kit_defaults() {
        for path in [
            super::WORDMARK,
            super::MASCOT,
            "icons/list-filter.svg",
            "icons/users.svg",
            "icons/bell-off.svg",
            "icons/message-circle-plus.svg",
            "icons/terminal.svg",
            "icons/messages-square.svg",
            "icons/folder-plus.svg",
            "icons/wrench.svg",
            "icons/circle-slash.svg",
            "icons/circle-x.svg",
            "icons/app-window.svg",
            "icons/archive.svg",
            "icons/circle-stop.svg",
            "icons/pin.svg",
            "icons/bell.svg",
            "icons/mail.svg",
            "icons/mail-open.svg",
        ] {
            let bytes = Assets.load(path).expect("loads").expect("bundled");
            assert!(
                String::from_utf8_lossy(&bytes).contains("<svg"),
                "{path} is an SVG"
            );
        }
    }

    #[test]
    fn the_filter_button_draws_the_official_apps_lucide_list_filter() {
        let bytes = Assets.load(LIST_FILTER).expect("loads").expect("bundled");
        let svg = String::from_utf8(bytes.to_vec()).expect("text");
        assert!(svg.contains("lucide-static v1.57.0"));
        assert!(svg.contains(r#"d="M2 5h20""#));
    }

    #[test]
    fn assets_serve_the_official_apps_lucide_loader_circle() {
        let bytes = Assets.load(LOADER_CIRCLE).expect("loads").expect("bundled");
        let svg = String::from_utf8(bytes.to_vec()).expect("text");
        assert!(svg.contains("lucide-static v1.57.0"), "{svg}");
        assert!(svg.contains(r#"d="M21 12a9 9 0 1 1-6.219-8.56""#), "{svg}");
    }
}
