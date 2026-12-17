//! The approval card, drawn as the official `ApprovalCard`'s binary mode:
//! pending (`ApprovalCard.tsx:1006-1137`) and responded (`:814-1004`), and
//! its question form (`AskUserQuestionForm.tsx:492-753`).

use std::rc::Rc;

use gpui_kit::base::{Checkbox, LogicalStyledExt as _, Radio};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Textarea, TextareaState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Entity, FocusHandle, Font, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled, StyledText, TestSupportExt as _, TextRun, Window, div,
    prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::{Approval, Form, Outcome, QuestionTitle, Status, Verdict};
use crate::profile_menu::key_chip;
use crate::sessions::lucide;
use crate::theme::AppColors;
use crate::{l10n, shared};

/// The card's corners (`rounded-lg`) and border.
const RADIUS: f32 = 8.;
/// Pending: `py-3 px-4`, `gap-2`; responded: `py-2 px-2.5`, `gap-1`.
const PENDING_PADDING: (f32, f32) = (12., 16.);
const PENDING_GAP: f32 = 8.;
const RESPONDED_PADDING: (f32, f32) = (8., 10.);
const RESPONDED_GAP: f32 = 4.;
/// The title (`text-ui`, 14 px on 1.6) and its icon (`size-4`).
const TITLE: f32 = 14.;
const LINE: f32 = 22.4;
const TITLE_ICON: f32 = 16.;
/// The space between the `·` and the policy name it introduces (one
/// space of `text-sm`).
const SEPARATOR_GAP: f32 = 4.;
/// `text-sm`: 13 px on 1.3.
const SMALL: f32 = 13.;
const SMALL_LINE: f32 = 16.9;
/// The argument preview (`max-h-64 rounded px-2 py-1`), JSON that reads
/// left to right in every language.
const PREVIEW_MAX: f32 = 256.;
const PREVIEW_RADIUS: f32 = 4.;
const PREVIEW_PADDING: (f32, f32) = (4., 8.);
/// The buttons (`size="sm"`: `h-7 px-2.5 rounded-md` inside a 1 px
/// border, a `size-3.5` icon with `mr-1` before the label in a `gap-1`
/// row) and their row (`pt-1`).
const BUTTON_HEIGHT: f32 = 28.;
const BUTTON_PADDING: f32 = 11.;
const BUTTON_RADIUS: f32 = 6.;
const BUTTON_ICON: f32 = 14.;
const BUTTON_ICON_GAP: f32 = 8.;
const BUTTONS_TOP: f32 = 4.;

/// The tooltip of an approval settled with no verdict (`max-w-72`, 13 px,
/// `py-1.5 px-2`, `rounded-lg`).
const TOOLTIP_WIDTH: f32 = 288.;
const TOOLTIP_PADDING: (f32, f32) = (6., 8.);

/// The question form's progress row (`flex items-center gap-2`), its
/// header chip (`rounded bg-muted px-1.5 py-0.5`) and the space under the
/// question (`mb-2`), between the rows (`gap-2`) and under the rows
/// (`mb-2` on the fieldset).
const CHIP_PADDING: (f32, f32) = (2., 6.);
const CHIP_RADIUS: f32 = 4.;
const QUESTION_GAP: f32 = 8.;
/// A row's radio or checkbox (13 px at `mt-1` on the 22.4 px label line)
/// and its key hint (`mt-0.5`).
const CONTROL_TOP: f32 = 4.;
/// Chromium's native radio and checkbox: 13 px with a 1 px ring; a checked
/// radio's 7 px dot, a checkbox's 2 px corners and its tick.
const CONTROL: f32 = 13.;
const CONTROL_DOT: f32 = 7.;
const CONTROL_RADIUS: f32 = 2.;
const CONTROL_TICK: f32 = 11.;
/// The keyboard focus ring around a row's control: 2 px, 1 px clear of it.
const FOCUS_RING: f32 = 2.;
const FOCUS_OFFSET: f32 = 1.;
const KEY_TOP: f32 = 2.;
/// A disabled button, drawn in its own colours at half strength
/// (`disabled:opacity-50`).
const DISABLED: f32 = 0.5;
/// The rows that show a digit key hint: the first nine.
const DIGIT_KEYS: usize = 9;
/// The text box's own inset before its text, taken back so the typed
/// answer lines up with the options' labels.
const TEXTAREA_INSET: f32 = 4.;
/// The space between a button's label and the key hint after it: the
/// row's `gap-1` and the hint's `ml-1.5`.
const KEY_GAP: f32 = 10.;
/// The submitted answers' list (`gap-0.5`) and the space between a
/// question and its answer (`gap-x-1.5`).
const ANSWERS_GAP: f32 = 2.;
const ANSWER_GAP: f32 = 6.;

pub type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// What the viewer did on a question form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Picked the option at this place of the question shown.
    Pick(usize),
    /// Picked the own-answer row.
    PickOwn,
    /// Went to this step.
    Go(usize),
    Submit,
    Cancel,
}

pub type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App) + 'static>;

/// The focus of a pending question card, which the page keeps: the card,
/// to tell whether a key was pressed inside it, and one handle per row
/// place for its radios or checkboxes.
pub struct FormFocus {
    pub card: FocusHandle,
    pub rows: Vec<FocusHandle>,
}

/// What the page knows of a question card's focus when it draws it.
#[derive(Clone, Copy)]
pub struct Focus<'a> {
    pub handles: &'a FormFocus,
    /// The row place whose control has keyboard focus.
    pub focused_row: Option<usize>,
}

/// The card for `approval`; `choose` takes the viewer's verdict, `act`
/// what they do on a question form, whose own answer to the question
/// shown is typed in `own_answer`.
pub fn render(
    approval: &Approval,
    choose: impl Fn(Verdict) -> OnClick,
    act: OnAct,
    own_answer: Option<&Entity<TextareaState>>,
    focus: Option<Focus>,
    requester: Option<OnClick>,
    cx: &App,
) -> AnyElement {
    let requester = requester_line(approval, requester, cx);
    match (approval.status(), approval.form()) {
        (Status::Pending, Some(form)) => {
            render_question(approval, form, act, own_answer, focus, requester, cx)
        }
        (Status::Pending, None) => render_pending(approval, choose, requester, cx),
        (Status::Responded(outcome), _) => render_responded(approval, outcome, requester, cx),
    }
}

/// An answered card, which has nothing to choose.
pub fn render_answered(approval: &Approval, requester: Option<OnClick>, cx: &App) -> AnyElement {
    let outcome = match approval.status() {
        Status::Responded(outcome) => outcome,
        Status::Pending => Outcome::Elsewhere,
    };
    let requester = requester_line(approval, requester, cx);
    render_responded(approval, outcome, requester, cx)
}

/// The first line of a card mirrored from a sub-agent: "Requested by
/// sub-agent" and its name as a link to it, or "Requested by a sub-agent"
/// while the name is not known (`SubagentRequesterLine`,
/// `ApprovalCard.tsx:262-280`).
fn requester_line(approval: &Approval, open: Option<OnClick>, cx: &App) -> Option<AnyElement> {
    approval.requester()?;
    let theme = cx.theme();
    let (lead, name) = match approval.requester_label() {
        Some(label) => (t!("sub_agents.requested_by").to_string(), label.to_owned()),
        None => (
            t!("sub_agents.requested_by_unknown").to_string(),
            t!("sub_agents.requested_link").to_string(),
        ),
    };
    let foreground = theme.foreground;
    Some(
        l10n::row(cx)
            .id(id(approval, "requester"))
            .test_support()
            .aria_label(shared(format!("{lead} {name}")))
            .flex_wrap()
            .gap(px(4.))
            .text_size(px(SMALL))
            .line_height(px(SMALL_LINE))
            .text_color(theme.muted_foreground)
            .child(lead)
            .child(
                div()
                    .id(id(approval, "requester-link"))
                    .test_support()
                    .role(Role::Link)
                    .aria_label(shared(name.clone()))
                    .cursor_pointer()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(foreground)
                    .underline()
                    .when_some(open, |link, open| link.on_click(open))
                    .child(name),
            )
            .into_any_element(),
    )
}

fn id(approval: &Approval, part: &str) -> SharedString {
    if part.is_empty() {
        SharedString::from(format!("approval-{}", approval.id()))
    } else {
        SharedString::from(format!("approval-{}-{part}", approval.id()))
    }
}

fn card(
    approval: &Approval,
    title: &str,
    border: Hsla,
    cx: &App,
) -> impl Styled + ParentElement + InteractiveElement + IntoElement + use<> {
    l10n::align_start(v_flex(), cx)
        .id(id(approval, ""))
        .test_support()
        .role(Role::Alert)
        .aria_label(shared(title))
        .w_full()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(border)
        .bg(AppColors::of(cx).card)
}

/// A labelled text element the tests and screen readers find by id.
fn text(
    approval: &Approval,
    part: &str,
    label: &str,
) -> impl Styled + ParentElement + IntoElement + use<> {
    div()
        .id(id(approval, part))
        .test_support()
        .aria_label(shared(label))
}

/// `text` drawn line by line, each line `<id>-<n>`: a language whose
/// paragraph GPUI cannot wrap (AGENTS.md, "Known limits") breaks it into
/// lines that each fit, and a single line wraps as usual.
fn lines(id: &SharedString, text: &str, cx: &App) -> Vec<AnyElement> {
    text.split('\n')
        .enumerate()
        .map(|(index, line)| {
            div()
                .id(SharedString::from(format!("{id}-{index}")))
                .test_support()
                .aria_label(shared(line))
                .text_start(cx)
                .child(line.to_owned())
                .into_any_element()
        })
        .collect()
}

fn title_row(
    approval: &Approval,
    icon: AnyElement,
    title: &str,
    phase: Option<&str>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let pending_question = approval.form().is_some() && approval.status() == Status::Pending;
    let policy = approval
        .policy_label()
        .filter(|_| !pending_question)
        .map(str::to_owned);
    let phase = phase.map(|phase| format!("({phase})"));
    let small = |part: &str, label: String| {
        text(approval, part, &label)
            .flex_shrink_0()
            .text_size(px(SMALL))
            .line_height(px(SMALL_LINE))
            .text_color(theme.muted_foreground)
            .child(label)
    };
    l10n::row(cx)
        .items_center()
        .gap(px(8.))
        .text_size(px(TITLE))
        .line_height(px(LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground)
        .child(icon)
        .child(
            text(approval, "title", title)
                .flex_shrink_0()
                .child(title.to_owned()),
        )
        .when_some(policy, |row, policy| {
            row.child(
                l10n::row(cx)
                    .items_center()
                    .gap(px(SEPARATOR_GAP))
                    .child(small("separator", "·".to_owned()))
                    .child(small("policy", policy)),
            )
        })
        .when_some(phase, |row, phase| row.child(small("phase", phase)))
        .into_any_element()
}

/// The gating message, the tool name of a harness bridge's message in
/// semibold.
fn message(approval: &Approval, size: f32, line: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let full = approval.message();
    let (lead, tool) = approval.message_parts();
    let body = match tool {
        Some(tool) => {
            let font = gpui_kit::font(theme.font_family.clone());
            let bold = Font {
                weight: FontWeight::SEMIBOLD,
                ..font.clone()
            };
            let run = |len: usize, font: Font| TextRun {
                len,
                font,
                color: theme.muted_foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            StyledText::new(format!("{lead}{tool}"))
                .with_runs(vec![run(lead.len(), font), run(tool.len(), bold)])
                .into_any_element()
        }
        None => full.to_owned().into_any_element(),
    };
    text(approval, "message", full)
        .w_full()
        .text_size(px(size))
        .line_height(px(line))
        .text_color(theme.muted_foreground)
        .text_start(cx)
        .child(body)
        .into_any_element()
}

fn render_pending(
    approval: &Approval,
    choose: impl Fn(Verdict) -> OnClick,
    requester: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let title = t!("transcript.approval.required").to_string();
    let icon = lucide("message-circle-question-mark").text_color(theme.yellow);
    let preview = approval.preview().map(|preview| {
        div()
            .id(id(approval, "preview"))
            .test_support()
            .aria_label(shared(preview.clone()))
            .w_full()
            .max_h(px(PREVIEW_MAX))
            .overflow_y_scroll()
            .rounded(px(PREVIEW_RADIUS))
            .bg(theme.muted)
            .py(px(PREVIEW_PADDING.0))
            .px(px(PREVIEW_PADDING.1))
            .font_family(theme.mono_font_family.clone())
            .text_size(px(SMALL))
            .line_height(px(SMALL_LINE))
            .text_color(theme.muted_foreground)
            .text_left()
            .child(preview)
    });
    let button = |part: &str, label: String, icon: Icon| {
        Button::new(id(approval, part))
            .h(px(BUTTON_HEIGHT))
            .px(px(BUTTON_PADDING))
            .rounded(ButtonRounded::Size(px(BUTTON_RADIUS)))
            .text_size(px(TITLE))
            .accessibility_label(shared(label.clone()))
            .child(
                l10n::row(cx)
                    .items_center()
                    .gap(px(BUTTON_ICON_GAP))
                    .child(icon.size(px(BUTTON_ICON)))
                    .child(label),
            )
    };
    let approve = button(
        "approve",
        t!("transcript.approval.approve").to_string(),
        Icon::new(IconName::Check),
    )
    .primary()
    .on_click(choose(Verdict::Accept));
    let reject = button(
        "reject",
        t!("transcript.approval.reject").to_string(),
        lucide("x"),
    )
    .outline()
    .bg(colors.settings_button)
    .border_color(colors.card_button_border)
    .text_color(theme.muted_foreground)
    .on_click(choose(Verdict::Decline));
    card(approval, &title, colors.card_border, cx)
        .py(px(PENDING_PADDING.0))
        .px(px(PENDING_PADDING.1))
        .gap(px(PENDING_GAP))
        .child(title_row(
            approval,
            icon.size(px(TITLE_ICON)).flex_shrink_0().into_any_element(),
            &title,
            approval.phase(),
            cx,
        ))
        .child(
            l10n::align_start(v_flex(), cx)
                .w_full()
                .gap(px(PENDING_GAP))
                .children(requester)
                .child(message(approval, TITLE, LINE, cx))
                .children(preview)
                .child(
                    l10n::row(cx)
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(BUTTONS_TOP))
                        .child(approve)
                        .child(reject),
                ),
        )
        .into_any_element()
}

fn render_responded(
    approval: &Approval,
    outcome: Outcome,
    requester: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let glyph = |icon: Icon| icon.size(px(TITLE_ICON)).flex_shrink_0();
    let muted = |icon: Icon| glyph(icon).text_color(theme.muted_foreground);
    let (icon, title) = match outcome {
        Outcome::Verdict(Verdict::Accept) => (
            glyph(Icon::new(IconName::Check))
                .text_color(theme.success)
                .into_any_element(),
            t!("transcript.approval.approved"),
        ),
        Outcome::Verdict(Verdict::Decline) => (
            glyph(lucide("x"))
                .text_color(theme.danger)
                .into_any_element(),
            t!("transcript.approval.rejected"),
        ),
        Outcome::Cancelled => (
            muted(Icon::new(IconName::Info)).into_any_element(),
            t!("transcript.approval.cancelled"),
        ),
        Outcome::Expired => (
            muted(lucide("clock")).into_any_element(),
            t!("transcript.approval.expired"),
        ),
        Outcome::Elsewhere => {
            let detail = t!("transcript.approval.elsewhere_detail").to_string();
            let tooltip = detail.clone();
            let tooltip_id = id(approval, "tooltip");
            (
                div()
                    .id(id(approval, "detail"))
                    .test_support()
                    .aria_label(shared(detail))
                    .tab_index(0)
                    .flex()
                    .flex_shrink_0()
                    .child(muted(Icon::new(IconName::Info)))
                    .tooltip(move |window, cx| {
                        let (tooltip, tooltip_id) = (tooltip.clone(), tooltip_id.clone());
                        Tooltip::element(move |_, cx| {
                            l10n::align_start(v_flex(), cx).children(lines(
                                &tooltip_id,
                                &tooltip,
                                cx,
                            ))
                        })
                        .max_w(px(TOOLTIP_WIDTH))
                        .py(px(TOOLTIP_PADDING.0))
                        .px(px(TOOLTIP_PADDING.1))
                        .rounded(px(RADIUS))
                        .text_size(px(SMALL))
                        .line_height(px(SMALL_LINE))
                        .build(window, cx)
                    })
                    .into_any_element(),
                t!("transcript.approval.elsewhere"),
            )
        }
    };
    let answers = approval.submitted_lines();
    let title = match answers {
        Some(_) => t!("transcript.question.submitted").to_string(),
        None => title.to_string(),
    };
    let hint = (outcome == Outcome::Expired).then(|| {
        let hint = t!("transcript.approval.expired_hint").to_string();
        l10n::align_start(v_flex(), cx)
            .id(id(approval, "hint"))
            .test_support()
            .aria_label(shared(hint.replace('\n', " ")))
            .w_full()
            .text_size(px(SMALL))
            .line_height(px(SMALL_LINE))
            .text_color(theme.muted_foreground)
            .children(lines(&id(approval, "hint"), &hint, cx))
    });
    card(approval, &title, AppColors::of(cx).card_border_muted, cx)
        .py(px(RESPONDED_PADDING.0))
        .px(px(RESPONDED_PADDING.1))
        .gap(px(RESPONDED_GAP))
        .child(title_row(approval, icon, &title, None, cx))
        .when(
            approval.form().is_none() || hint.is_some() || answers.is_some() || requester.is_some(),
            |card| {
                card.child(
                    l10n::align_start(v_flex(), cx)
                        .w_full()
                        .gap(px(RESPONDED_GAP))
                        .children(requester)
                        .when(approval.form().is_none(), |body| {
                            body.child(message(approval, SMALL, SMALL_LINE, cx))
                        })
                        .children(answers.map(|answers| render_answers(approval, answers, cx)))
                        .children(hint),
                )
            },
        )
        .into_any_element()
}

/// The submitted answers, one line per question: the question muted, the
/// answer after it in medium weight (`ApprovalCard.tsx:979-989`).
fn render_answers(
    approval: &Approval,
    answers: Vec<(String, Option<String>)>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    l10n::align_start(v_flex(), cx)
        .id(id(approval, "answers"))
        .w_full()
        .gap(px(ANSWERS_GAP))
        .text_size(px(SMALL))
        .line_height(px(SMALL_LINE))
        .text_color(theme.muted_foreground)
        .children(
            answers
                .into_iter()
                .enumerate()
                .map(|(index, (question, answer))| {
                    let answer =
                        answer.unwrap_or_else(|| t!("transcript.question.secret").to_string());
                    l10n::row(cx)
                        .id(id(approval, &format!("answer-{index}")))
                        .test_support()
                        .aria_label(shared(format!("{question} {answer}")))
                        .w_full()
                        .flex_wrap()
                        .items_baseline()
                        .gap_x(px(ANSWER_GAP))
                        .child(question)
                        .child(div().font_weight(FontWeight::MEDIUM).child(answer))
                }),
        )
        .into_any_element()
}

/// A footer button of the question form: outline, or primary for Submit,
/// with its icon before or after the label and a key hint at its end.
fn form_button(
    approval: &Approval,
    part: &str,
    label: String,
    (lead, trail): (Option<Icon>, Option<Icon>),
    key: Option<&str>,
    primary: bool,
    cx: &App,
) -> Button {
    let colors = AppColors::of(cx);
    let theme = cx.theme();
    let button = Button::new(id(approval, part))
        .h(px(BUTTON_HEIGHT))
        .px(px(BUTTON_PADDING))
        .rounded(ButtonRounded::Size(px(BUTTON_RADIUS)))
        .text_size(px(TITLE))
        .accessibility_label(shared(label.clone()))
        .child(
            l10n::row(cx)
                .items_center()
                .gap(px(BUTTON_ICON_GAP))
                .children(lead.map(|icon| icon.size(px(BUTTON_ICON))))
                .child(label)
                .children(trail.map(|icon| icon.size(px(BUTTON_ICON))))
                .children(key.map(|key| {
                    key_chip(key.to_owned(), cx)
                        .ms(px(KEY_GAP - BUTTON_ICON_GAP), cx)
                        .text_color(theme.muted_foreground)
                })),
        );
    if primary {
        return button
            .primary()
            .bg(theme.button_primary)
            .border_color(theme.button_primary)
            .text_color(theme.button_primary_foreground);
    }
    button
        .outline()
        .bg(colors.settings_button)
        .border_color(colors.card_button_border)
        .text_color(theme.foreground)
}

/// The pending question card: one question at a time, its options and own
/// answer, and Prev, Next or Submit, and Cancel.
fn render_question(
    approval: &Approval,
    form: &Form,
    act: OnAct,
    own_answer: Option<&Entity<TextareaState>>,
    focus: Option<Focus>,
    requester: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let title = match approval.question_title() {
        QuestionTitle::Claude => t!("transcript.question.title"),
        QuestionTitle::Antigravity => t!("transcript.question.title_antigravity"),
        QuestionTitle::Codex => t!("transcript.question.title_codex"),
        QuestionTitle::Cursor => t!("transcript.question.title_cursor"),
        QuestionTitle::Pi => t!("transcript.question.title_pi"),
        QuestionTitle::Devin => t!("transcript.question.title_devin"),
        QuestionTitle::Message => approval.message().to_owned().into(),
    }
    .to_string();
    let icon = lucide("message-circle-question-mark")
        .text_color(theme.yellow)
        .size(px(TITLE_ICON))
        .flex_shrink_0()
        .into_any_element();
    let on = |what: Act| {
        let act = act.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| act(what, window, cx)
    };
    let changed = |what: Act| {
        let act = act.clone();
        move |window: &mut Window, cx: &mut App| act(what, window, cx)
    };
    let step = form.step();
    let count = form.questions().len();
    let mut body = l10n::align_start(v_flex(), cx)
        .w_full()
        .gap(px(PENDING_GAP))
        .children(requester);
    if let Some(question) = form.questions().get(step) {
        let answer = form.answer(step);
        let progress = t!("transcript.question.progress", n = step + 1, total = count).to_string();
        let small = |part: &str, label: String| {
            text(approval, part, &label)
                .flex_shrink_0()
                .text_size(px(SMALL))
                .line_height(px(SMALL_LINE))
                .text_color(theme.muted_foreground)
                .child(label)
        };
        let header = (!question.header.is_empty()).then(|| {
            small("header", question.header.clone())
                .py(px(CHIP_PADDING.0))
                .px(px(CHIP_PADDING.1))
                .rounded(px(CHIP_RADIUS))
                .bg(theme.muted)
        });
        body = body.child(
            l10n::row(cx)
                .items_center()
                .gap(px(8.))
                .child(small("progress", progress))
                .children(header),
        );
        let control =
            |place: usize, part: String, label: String, checked: bool, what: Act| -> AnyElement {
                let handle = focus.and_then(|focus| focus.handles.rows.get(place));
                let ring = focus.is_some_and(|focus| focus.focused_row == Some(place));
                let indicator = indicator(question.multi_select, checked, ring, cx);
                let on_change = changed(what);
                if question.multi_select {
                    Checkbox::new(id(approval, &part))
                        .checked(checked)
                        .accessibility_label(shared(label))
                        .when_some(handle, |checkbox, handle| checkbox.track_focus(handle))
                        .on_change(move |_, _, window, cx| on_change(window, cx))
                        .child(indicator)
                        .into_any_element()
                } else {
                    Radio::new(id(approval, &part))
                        .checked(checked)
                        .accessibility_label(shared(label))
                        .when_some(handle, |radio, handle| radio.track_focus(handle))
                        .on_change(move |_, _, window, cx| on_change(window, cx))
                        .child(indicator)
                        .into_any_element()
                }
            };
        let key = |part: String, number: usize| {
            (number <= DIGIT_KEYS).then(|| {
                div()
                    .id(id(approval, &part))
                    .test_support()
                    .flex_shrink_0()
                    .mt(px(KEY_TOP))
                    .child(key_chip(number.to_string(), cx).text_color(theme.muted_foreground))
            })
        };
        let rows = question.options.iter().enumerate().map(|(index, option)| {
            let checked =
                answer.chosen.contains(&option.label) && (question.multi_select || !answer.own);
            let part = format!("option-{index}");
            let description = (!option.description.is_empty()).then(|| {
                text(
                    approval,
                    &format!("{part}-description"),
                    &option.description,
                )
                .text_size(px(SMALL))
                .line_height(px(SMALL_LINE))
                .text_color(theme.muted_foreground)
                .text_start(cx)
                .child(option.description.clone())
            });
            l10n::row(cx)
                .w_full()
                .items_start()
                .gap(px(8.))
                .child(div().flex_shrink_0().mt(px(CONTROL_TOP)).child(control(
                    index,
                    part.clone(),
                    option.label.clone(),
                    checked,
                    Act::Pick(index),
                )))
                .child(
                    l10n::align_start(v_flex(), cx)
                        .id(id(approval, &format!("{part}-text")))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .on_click(on(Act::Pick(index)))
                        .child(
                            text(approval, &format!("{part}-label"), &option.label)
                                .text_size(px(TITLE))
                                .line_height(px(LINE))
                                .text_color(theme.foreground)
                                .text_start(cx)
                                .child(option.label.clone()),
                        )
                        .children(description),
                )
                .children(key(format!("{part}-key"), index + 1))
                .into_any_element()
        });
        let own = question.own_answer.then(|| {
            l10n::row(cx)
                .w_full()
                .items_start()
                .gap(px(8.))
                .child(div().flex_shrink_0().mt(px(CONTROL_TOP)).child(control(
                    question.options.len(),
                    "own".to_owned(),
                    t!("transcript.question.own_select").to_string(),
                    answer.own,
                    Act::PickOwn,
                )))
                .child(
                    div()
                        .id(id(approval, "own-answer"))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .ms(px(-TEXTAREA_INSET), cx)
                        .children(own_answer.map(|input| {
                            Textarea::new(input)
                                .appearance(false)
                                .xsmall()
                                .aria_label(shared(t!("transcript.question.own_label")))
                                .w_full()
                                .p_0()
                                .text_size(px(TITLE))
                                .line_height(px(LINE))
                        })),
                )
                .children(key("own-key".to_owned(), question.options.len() + 1))
        });
        body = body.child(
            l10n::align_start(v_flex(), cx)
                .w_full()
                .pb(px(QUESTION_GAP))
                .child(
                    text(approval, "question", &question.question)
                        .w_full()
                        .pb(px(QUESTION_GAP))
                        .text_size(px(TITLE))
                        .line_height(px(LINE))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .text_start(cx)
                        .child(question.question.clone()),
                )
                .child(
                    l10n::align_start(v_flex(), cx)
                        .w_full()
                        .gap(px(QUESTION_GAP))
                        .children(rows)
                        .children(own),
                ),
        );
    }
    let last = step + 1 >= count;
    let finished = form.first_unanswered().is_none() && form.all_seen();
    let enter = "\u{21B5}";
    let prev = form_button(
        approval,
        "prev",
        t!("transcript.question.prev").to_string(),
        (Some(Icon::new(l10n::back_icon(cx))), None),
        None,
        false,
        cx,
    )
    .disabled(step == 0)
    .when(step == 0, |button| button.opacity(DISABLED))
    .on_click(on(Act::Go(step.saturating_sub(1))));
    let forward = if last {
        let blocked = form.first_unanswered().map(|index| {
            let header = &form.questions()[index].header;
            if header.is_empty() {
                t!("transcript.question.blocked", n = index + 1).to_string()
            } else {
                t!(
                    "transcript.question.blocked_header",
                    n = index + 1,
                    header = header
                )
                .to_string()
            }
        });
        form_button(
            approval,
            "submit",
            t!("transcript.question.submit").to_string(),
            (Some(Icon::new(IconName::Check)), None),
            finished.then_some(enter),
            true,
            cx,
        )
        .disabled(blocked.is_some())
        .when(blocked.is_some(), |button| button.opacity(DISABLED))
        .when_some(blocked, |button, reason| button.tooltip(reason))
        .on_click(on(Act::Submit))
    } else {
        form_button(
            approval,
            "next",
            t!("transcript.question.next").to_string(),
            (None, Some(Icon::new(l10n::forward_icon(cx)))),
            (!finished).then_some(enter),
            false,
            cx,
        )
        .on_click(on(Act::Go(step + 1)))
    };
    let cancel = form_button(
        approval,
        "cancel",
        t!("transcript.question.cancel").to_string(),
        (Some(lucide("x")), None),
        Some("Esc"),
        false,
        cx,
    )
    .on_click(on(Act::Cancel));
    body = body.child(
        l10n::row(cx)
            .w_full()
            .items_center()
            .gap(px(8.))
            .child(prev)
            .child(forward)
            .child(div().flex_1())
            .child(cancel),
    );
    card(approval, &title, colors.card_border, cx)
        .when_some(focus, |card, focus| card.track_focus(&focus.handles.card))
        .py(px(PENDING_PADDING.0))
        .px(px(PENDING_PADDING.1))
        .gap(px(PENDING_GAP))
        .child(title_row(approval, icon, &title, None, cx))
        .child(body)
        .into_any_element()
}

/// A row's radio or checkbox as Chromium draws a native one: an unchecked
/// ring, a checked radio's ring and dot, a checked box filled with its
/// tick, and a ring around it while it has keyboard focus.
fn indicator(multi: bool, checked: bool, focused: bool, cx: &App) -> Div {
    let colors = AppColors::of(cx);
    let radius = if multi { CONTROL_RADIUS } else { CONTROL / 2. };
    let fill = if multi && checked {
        colors.choice_accent
    } else {
        colors.choice_fill
    };
    let border = if checked {
        colors.choice_accent
    } else {
        colors.choice_border
    };
    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size(px(CONTROL))
        .rounded(px(radius))
        .border_1()
        .border_color(border)
        .bg(fill)
        .when(checked && !multi, |radio| {
            radio.child(
                div()
                    .size(px(CONTROL_DOT))
                    .rounded(px(CONTROL_DOT / 2.))
                    .bg(colors.choice_accent),
            )
        })
        .when(checked && multi, |checkbox| {
            checkbox.child(
                Icon::new(IconName::Check)
                    .size(px(CONTROL_TICK))
                    .text_color(colors.choice_fill),
            )
        })
        .when(focused, |control| {
            let inset = -(1. + FOCUS_OFFSET + FOCUS_RING);
            control.child(
                div()
                    .absolute()
                    .inset(px(inset))
                    .rounded(px(radius - inset))
                    .border(px(FOCUS_RING))
                    .border_color(cx.theme().ring),
            )
        })
}
