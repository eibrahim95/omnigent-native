//! The actions under a message, as the official transcript draws them
//! (`chatBubbleParts.tsx`): under a reply Copy, Fork from here, Copy link
//! and its time (`:1803-1855`); under the viewer's message its time, Copy,
//! Edit and resend and Copy link (`:1525-1590`). They show while the
//! pointer is over the message or one of them has focus, and always under
//! the last message when the agent wrote it and the session is idle
//! (`:1207-1208`, `Transcript.tsx:943`). Copy writes the message's source;
//! the others belong to later specs and are greyed out (D11-5).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use jiff::{Timestamp, ZonedDateTime};
use rust_i18n::t;

use super::copy::CopyButton;
use crate::l10n;
use crate::sessions::lucide;
use crate::shared;

/// The row (`leading-4`, `gap-3`), its buttons (`size-3.5`, icons 14 px,
/// `rounded-sm`) and its time (`text-sm`, `foreground/56`).
pub const ROW: f32 = 16.;
const GAP: f32 = 12.;
const BUTTON: f32 = 14.;
const BUTTON_RADIUS: f32 = 4.;
const TIME_TEXT: f32 = 13.;
const TIME_ALPHA: f32 = 0.56;

/// Whose message the actions are under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    User,
    Assistant,
}

/// The group a message's actions show with on hover.
pub fn group(key: &str) -> SharedString {
    SharedString::from(format!("transcript-message-{key}"))
}

#[derive(IntoElement)]
pub struct MessageActions {
    key: String,
    author: Author,
    /// What Copy writes, or `None` when the message has no text to copy.
    source: Option<SharedString>,
    time: Option<String>,
    kept: bool,
}

impl MessageActions {
    pub fn new(
        key: &str,
        author: Author,
        source: Option<String>,
        created_at: Option<f64>,
        kept: bool,
    ) -> Self {
        Self {
            key: key.to_owned(),
            author,
            source: source.map(SharedString::from),
            time: created_at.and_then(|at| message_time(at, &ZonedDateTime::now())),
            kept,
        }
    }
}

impl RenderOnce for MessageActions {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = &self.key;
        let id = |part: &str| SharedString::from(format!("transcript-{part}-{key}"));
        let focus = window
            .use_keyed_state(id("actions-focus"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let theme = cx.theme();
        let button = |name: &str, label: String| {
            Button::new(id(name))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .foreground(theme.muted_foreground)
                        .hover_foreground(theme.foreground),
                )
                .xsmall()
                .size(px(BUTTON))
                .min_w(px(BUTTON))
                .p_0()
                .rounded(px(BUTTON_RADIUS))
                .accessibility_label(shared(label.clone()))
                .tooltip(shared(label))
        };
        let copy = self.source.map(|source| {
            CopyButton::new(
                id("copy"),
                button("copy", t!("transcript.copy_message").to_string()),
                source,
                shared(t!("transcript.copied")),
            )
        });
        let greyed = |name: &str, icon: &str, label: String| {
            button(name, label)
                .icon(lucide(icon).size(px(BUTTON)))
                .disabled(true)
        };
        let link = greyed("link", "link-2", t!("transcript.copy_link").to_string());
        let time = self.time.map(|time| {
            div()
                .id(id("time"))
                .test_support()
                .aria_label(shared(time.clone()))
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(TIME_TEXT))
                .line_height(px(ROW))
                .text_color(theme.foreground.opacity(TIME_ALPHA))
                .child(time)
        });
        let row = l10n::row(cx)
            .id(id("actions"))
            .test_support()
            .track_focus(&focus)
            .h(px(ROW))
            .flex_shrink_0()
            .items_center()
            .gap(px(GAP));
        let row = match self.author {
            Author::Assistant => row
                .children(copy)
                .child(greyed(
                    "fork",
                    "split",
                    t!("transcript.fork_here").to_string(),
                ))
                .child(link)
                .children(time),
            Author::User => row
                .children(time)
                .children(copy)
                .child(greyed(
                    "edit",
                    "pencil",
                    t!("transcript.edit_resend").to_string(),
                ))
                .child(link),
        };
        // Shown while one of them has focus (`group-focus-within`). GPUI's
        // `in_focus` is the other way round: inside the focused element.
        let focus_within = focus.contains_focused(window, cx);
        row.when(!self.kept && !focus_within, |row| {
            row.opacity(0.)
                .group_hover(group(key), |style| style.opacity(1.))
        })
    }
}

/// When a message was sent, as the official app reads it
/// (`formatMessageTimestamp`, `lib/relativeTime.ts:40-50`): the time alone
/// today, the day before it on another day, and the year too in another
/// year, all on `now`'s clock. `None` for a missing stamp.
pub fn message_time(at: f64, now: &ZonedDateTime) -> Option<String> {
    if !at.is_finite() || at == 0. {
        return None;
    }
    let stamp = Timestamp::from_millisecond((at * 1000.).round() as i64).ok()?;
    let local = stamp.to_zoned_datetime(now.time_zone().clone());
    let hour = local.hour();
    let time = t!(
        "transcript.time",
        hour = (hour + 11) % 12 + 1,
        minute = format!("{:02}", local.minute()),
        period = if hour < 12 {
            t!("transcript.am")
        } else {
            t!("transcript.pm")
        }
    )
    .to_string();
    if local.date() == now.date() {
        return Some(time);
    }
    let month = t!(format!("transcript.months.{}", local.month()));
    let day = if local.year() == now.year() {
        t!("transcript.day", month = month, day = local.day())
    } else {
        t!(
            "transcript.day_year",
            month = month,
            day = local.day(),
            year = local.year()
        )
    };
    Some(t!("transcript.day_time", day = day, time = time).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    /// 2026-12-12 21:26:34 UTC.
    const SENT: i64 = 1_797_110_794;

    fn at(second: i64) -> ZonedDateTime {
        Timestamp::from_second(second)
            .expect("a time")
            .to_zoned_datetime(TimeZone::UTC)
    }

    #[test]
    fn message_time_reads_as_the_official_timestamp() {
        let sent = SENT as f64;
        assert_eq!(
            message_time(sent, &at(SENT + 3600)).as_deref(),
            Some("9:26 PM"),
            "the time alone the same day"
        );
        assert_eq!(
            message_time(sent, &at(SENT + 86_400)).as_deref(),
            Some("Dec 12, 9:26 PM"),
            "the day before it on another day"
        );
        assert_eq!(
            message_time(sent, &at(SENT + 30 * 86_400)).as_deref(),
            Some("Dec 12, 2026, 9:26 PM"),
            "and the year in another year"
        );
        let midnight = SENT + 2 * 3600 + 34 * 60 - 34 + 5 * 60;
        assert_eq!(
            message_time(midnight as f64, &at(midnight)).as_deref(),
            Some("12:05 AM")
        );
        let noon = midnight + 12 * 3600 - 5 * 60;
        assert_eq!(
            message_time(noon as f64, &at(noon)).as_deref(),
            Some("12:00 PM")
        );
        assert_eq!(message_time(0., &at(SENT)), None, "no stamp, no time");
        assert_eq!(message_time(f64::NAN, &at(SENT)), None);
    }
}
