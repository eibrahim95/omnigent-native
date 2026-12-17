//! An opened tool call, as the official card draws it
//! (`components/blocks/ToolCard.tsx`, `ToolCodePanel.tsx`, `ToolValueView.tsx`
//! at v0.24.0): a shell call as a terminal panel, any other call as its
//! input and result, under Fields and Raw tabs, a reported failure in the
//! error box. Which folds are open, which calls show Raw, the wrap toggle
//! and the copied button belong to the page, in [`ToolCards`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative,
};
use rust_i18n::t;
use serde_json::{Map, Value};

use super::code::{CodeWrap, HighlightedLine, highlight_lines, styled_line};
use super::edit_diff::{self, EditDiff, FileDiffKind};
use super::large::{self, LargeText, Output};
use super::model::{ToolRow, ToolState};
use super::tool_call::{
    ResultView, ShellFormat, ShellOutput, humanize_key, parse_shell_output, present_result,
    pretty_if_json, pretty_json, shell_call,
};
use super::view::{TranscriptPage, tool_duration};
use crate::l10n;
use crate::sessions::lucide;
use crate::shared;

/// `text-sm`: 13 px on a 1.3 line.
const SMALL: f32 = 13.;
const SMALL_LINE: f32 = 16.9;
/// `text-ui`: the empty and pending states' 14 px.
const UI: f32 = 14.;
/// A field label's widest (`max-w-48`) and a cell's padding (`px-2.5`).
const LABEL_MAX: f32 = 192.;
const CELL_X: f32 = 10.;
/// Past this depth a value is compact JSON (`MAX_FIELD_DEPTH`).
const MAX_FIELD_DEPTH: usize = 3;
/// Rows a field list shows before "and N more" (`MAX_LIST_ROWS`).
const MAX_LIST_ROWS: usize = 50;
/// Lists of up to this many short values are chips (`MAX_INLINE_CHIPS`,
/// `INLINE_CHIP_MAX_CHARS`).
const MAX_INLINE_CHIPS: usize = 20;
const CHIP_MAX_CHARS: usize = 60;
/// Longer strings go in a box (`INLINE_STRING_MAX_CHARS`).
const INLINE_STRING_MAX_CHARS: usize = 300;
/// The `$ ` before a command; the space does not break.
const PROMPT: &str = "$\u{a0}";

/// Which folds of the page are open, and how opened calls show.
#[derive(Default)]
pub(super) struct ToolCards {
    /// Open folds: `tool:<call key>`, `run:<key>`, `worked:<key>`.
    open: HashSet<String>,
    /// Calls showing Raw: a shell call's raw payloads, another call's Raw
    /// tab.
    raw: HashSet<String>,
    /// The copy button that just copied, shown as copied for 2 s.
    copied: Option<SharedString>,
    _copied_reset: Option<Task<()>>,
    /// Where each "Worked for" row was last drawn, to bring an opened one
    /// to the top.
    fold_rows: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// What each opened call reads as, kept while its arguments and output
    /// stay the same, so a frame does not read them again.
    bodies: RefCell<HashMap<String, Rc<Body>>>,
    /// What each message's text reads as, by its item id, kept while the
    /// text stays the same.
    texts: RefCell<HashMap<String, Rc<LargeText>>>,
    /// The scroll of each opened full view, by its id.
    lists: RefCell<HashMap<String, large::Scroll>>,
}

impl ToolCards {
    pub(super) fn is_open(&self, fold: &str) -> bool {
        self.open.contains(fold)
    }

    /// Opens or closes `fold`, and says whether it is open now.
    pub(super) fn toggle(&mut self, fold: &str) -> bool {
        if self.open.remove(fold) {
            false
        } else {
            self.open.insert(fold.to_owned());
            true
        }
    }

    /// Where the `Worked for` row `key` was last drawn.
    pub(super) fn fold_row(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.fold_rows.borrow().get(key).copied()
    }

    /// Keeps where the `Worked for` row `key`, the first child of `row`,
    /// is drawn.
    pub(super) fn track_fold_row(&self, key: &str, row: Div) -> Div {
        let rows = self.fold_rows.clone();
        let key = key.to_owned();
        row.on_children_prepainted(move |bounds, _, _| {
            if let Some(bounds) = bounds.first() {
                rows.borrow_mut().insert(key.clone(), *bounds);
            }
        })
    }

    /// Shows `id` as copied, until `reset` clears it.
    pub(super) fn copied(&mut self, id: SharedString, reset: Task<()>) {
        self.copied = Some(id);
        self._copied_reset = Some(reset);
    }

    pub(super) fn clear_copied(&mut self) {
        self.copied = None;
    }

    fn toggle_raw(&mut self, key: &str) {
        if !self.raw.remove(key) {
            self.raw.insert(key.to_owned());
        }
    }

    fn set_raw(&mut self, key: &str, raw: bool) {
        if raw {
            self.raw.insert(key.to_owned());
        } else {
            self.raw.remove(key);
        }
    }

    /// What message `id`'s `text` reads as, worked out once per text.
    pub(super) fn text(&self, id: &str, text: &str) -> Rc<LargeText> {
        let mut texts = self.texts.borrow_mut();
        if let Some(known) = texts.get(id)
            && known.text.as_ref() == text
        {
            return known.clone();
        }
        let known = Rc::new(LargeText::of(text));
        texts.insert(id.to_owned(), known.clone());
        known
    }

    /// The scroll of full view `id` over `count` rows.
    pub(super) fn list(&self, id: &str, count: usize) -> large::Scroll {
        let mut lists = self.lists.borrow_mut();
        if let Some(scroll) = lists.get(id)
            && scroll.count() == count
        {
            return scroll.clone();
        }
        let scroll = large::Scroll::new(count);
        lists.insert(id.to_owned(), scroll.clone());
        scroll
    }

    fn body(&self, row: &ToolRow) -> Rc<Body> {
        let mut bodies = self.bodies.borrow_mut();
        if let Some(body) = bodies.get(&row.key)
            && Arc::ptr_eq(&body.arguments, &row.arguments)
            && match (&body.output, &row.output) {
                (Some(known), Some(output)) => Arc::ptr_eq(known, output),
                (None, None) => true,
                _ => false,
            }
        {
            return body.clone();
        }
        let body = Rc::new(Body::of(row));
        bodies.insert(row.key.clone(), body.clone());
        body
    }
}

/// What an opened call reads as, worked out once from its arguments and
/// output. Texts are shared, so drawing them copies nothing.
struct Body {
    arguments: Arc<Value>,
    output: Option<Arc<str>>,
    /// The arguments as two-space JSON, highlighted: the Raw input and
    /// what it copies.
    input: Output,
    /// The output as Raw shows and copies it: JSON indented, anything else
    /// as it is, and its lines as the Raw panel highlights them.
    raw_output: Option<Output>,
    kind: BodyKind,
}

// One body per opened call, held in an `Rc` and never moved about.
#[allow(clippy::large_enum_variant)]
enum BodyKind {
    Shell {
        command: SharedString,
        /// The command highlighted as bash (`language="bash"`).
        command_lines: Vec<HighlightedLine>,
        /// The parsed output, once it came, and what it printed.
        shell: Option<(ShellOutput, Output)>,
    },
    Generic {
        result: Option<Shown>,
        /// A file edit's or write's change, drawn in place of the fields
        /// under the switch's "Diff" (`FILE_EDIT_VIEW`, `toolViews.ts:32-36`).
        edit: Option<EditBody>,
    },
}

/// What a file edit's Diff view shows (`FileEditBody.tsx`).
struct EditBody {
    /// The change and its lines, highlighted as a diff (a write over a
    /// file: as text).
    diff: Option<(EditDiff, Output)>,
    /// The failure the output reports.
    error: Option<SharedString>,
    /// Output that does not say the change applied, shown above it.
    unconfirmed: bool,
    /// The output as it came, for the output panel.
    output: Option<Output>,
}

impl EditBody {
    fn of(row: &ToolRow) -> Self {
        let output = row.output.as_deref();
        let diff = edit_diff::file_edit_diff(&row.name, &row.arguments, output).map(|diff| {
            // A written file shows plain: its old content is not recorded.
            let language = (diff.file.kind != FileDiffKind::Write).then_some("diff");
            let text = Output::new(diff.file.text.clone(), language);
            (diff, text)
        });
        let error = output.and_then(|output| {
            edit_diff::edit_error(output).or_else(|| {
                (row.state == ToolState::Failed)
                    .then(|| output.trim())
                    .map(|output| {
                        if output.is_empty() {
                            t!("transcript.tool.edit_failed_empty").to_string()
                        } else {
                            output.to_owned()
                        }
                    })
            })
        });
        let unconfirmed = output.is_some_and(|output| {
            error.is_none()
                && !output.trim().is_empty()
                && !edit_diff::edit_applied(&row.name, output)
        });
        Self {
            diff,
            error: error.map(SharedString::from),
            unconfirmed,
            output: output.map(|output| Output::new(output.to_owned(), None)),
        }
    }
}

/// A generic call's result, its texts shared.
enum Shown {
    Error {
        message: SharedString,
        fields: Option<Map<String, Value>>,
    },
    Fields(Value),
    Inline(SharedString),
    Panel(Output),
}

impl Body {
    fn of(row: &ToolRow) -> Self {
        let kind = match shell_call(&row.name, &row.arguments) {
            Some(call) => BodyKind::Shell {
                shell: row.output.as_deref().map(|output| {
                    let shell = parse_shell_output(output, call.format);
                    let text = Output::new(shell.text.clone(), None);
                    (shell, text)
                }),
                command_lines: highlight_lines("bash", &call.command),
                command: call.command.into(),
            },
            None => BodyKind::Generic {
                edit: edit_diff::is_file_edit(&row.name).then(|| EditBody::of(row)),
                result: row
                    .output
                    .as_deref()
                    .map(|output| match present_result(output) {
                        ResultView::Error { message, fields } => Shown::Error {
                            message: message.into(),
                            fields,
                        },
                        ResultView::Fields(value) => Shown::Fields(value),
                        ResultView::Inline(text) => Shown::Inline(text.into()),
                        ResultView::Panel(text) => Shown::Panel(Output::new(text, None)),
                    }),
            },
        };
        // A shell's raw result is JSON only for `sys_os_shell`; any other
        // call's is read as JSON (`OutputSection`'s default).
        let result_language = match shell_call(&row.name, &row.arguments) {
            Some(call) if call.format != ShellFormat::SysOsJson => "text",
            _ => "json",
        };
        let input_json = pretty_json(&row.arguments);
        Self {
            arguments: row.arguments.clone(),
            output: row.output.clone(),
            input: Output::new(input_json, Some("json")),
            raw_output: row
                .output
                .as_deref()
                .map(|output| Output::new(pretty_if_json(output), Some(result_language))),
            kind,
        }
    }
}

/// A copy action: its button's id, what it writes and its label.
#[derive(Clone)]
struct Copy {
    id: SharedString,
    text: SharedString,
    label: String,
}

/// The id of part `part` of call `key`.
fn call_id(key: &str, part: &str) -> SharedString {
    SharedString::from(format!("transcript-tool-{key}-{part}"))
}

/// An opened call's body: a start-side rule, indented 8 + 12 px
/// (`mt-1 ml-2 border-l pl-3 py-1 text-sm`, `ToolCard.tsx:195`).
pub(super) fn render_tool_body(
    cards: &ToolCards,
    row: &ToolRow,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let body = cards.body(row);
    let theme = cx.theme();
    let content = match &body.kind {
        BodyKind::Shell {
            command,
            command_lines,
            shell,
        } => render_shell(
            cards,
            row,
            &body,
            (command, command_lines),
            shell.as_ref(),
            cx,
        ),
        BodyKind::Generic { result, edit } => {
            render_generic(cards, row, &body, result.as_ref(), edit.as_ref(), cx)
        }
    };
    v_flex()
        .id(call_id(&row.key, "body"))
        .test_support()
        .self_stretch()
        .mt(px(4.))
        .ms(px(8.), cx)
        .border_s(px(1.), cx)
        .border_color(theme.border)
        .ps(px(12.), cx)
        .py(px(4.))
        .text_size(px(SMALL))
        .line_height(px(SMALL_LINE))
        .text_color(theme.foreground)
        .child(content)
        .into_any_element()
}

/// The terminal panel: the folder, the caption buttons, `$ command`, the
/// output and the exit status (`ShellTerminalPanel`, `ToolCard.tsx:651-787`);
/// Raw adds the input and result payloads under it.
fn render_shell(
    cards: &ToolCards,
    row: &ToolRow,
    body: &Body,
    (command, command_lines): (&SharedString, &[HighlightedLine]),
    shell: Option<&(ShellOutput, Output)>,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let key = &row.key;
    let raw = cards.raw.contains(key);
    let wrap = CodeWrap::get(cx);
    let mono = theme.mono_font_family.clone();
    let printed = shell
        .filter(|(shell, _)| !shell.text.is_empty())
        .map(|(_, output)| output);
    let cwd = row
        .arguments
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_owned)
        .or_else(|| shell.and_then(|(shell, _)| shell.cwd.clone()));
    let raw_key = key.clone();
    let actions = l10n::row(cx)
        .flex_shrink_0()
        .gap(px(4.))
        .child(wrap_button(call_id(key, "wrap"), cx))
        .child(copy_button(
            cards,
            Copy {
                id: call_id(key, "copy-command"),
                text: command.clone(),
                label: t!("transcript.tool.copy_command").to_string(),
            },
            Some(t!("transcript.tool.command").to_string()),
            cx,
        ))
        .children(printed.map(|output| {
            copy_button(
                cards,
                Copy {
                    id: call_id(key, "copy-output"),
                    text: output.text.clone(),
                    label: t!("transcript.tool.copy_output").to_string(),
                },
                Some(t!("transcript.tool.output").to_string()),
                cx,
            )
        }))
        .child(
            Button::new(call_id(key, "raw"))
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(6.))
                .rounded(px(4.))
                .label(shared(t!("transcript.tool.raw")))
                .text_size(px(SMALL))
                .text_color(if raw {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .toggled(raw)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_tools(cx, |cards| cards.toggle_raw(&raw_key));
                })),
        );
    let head = match &cwd {
        Some(cwd) => div()
            .flex()
            .flex_row_dir(cx)
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(8.))
            .gap_y(px(4.))
            .px(px(12.))
            .pt(px(6.))
            .child(
                div()
                    .id(call_id(key, "cwd"))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(shared(cwd))
                    .min_w_0()
                    .truncate()
                    .text_left()
                    .font_family(mono.clone())
                    .text_color(theme.muted_foreground)
                    .child(cwd.clone()),
            )
            .child(div().flex().flex_1().justify_end().child(actions)),
        None => l10n::row(cx)
            .justify_end()
            .px(px(12.))
            .pt(px(6.))
            .child(actions),
    };
    // One prompt for the whole script, before its first line, as a
    // terminal shows a pasted block.
    let prompt = HighlightStyle {
        color: Some(theme.muted_foreground),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let lines = command_lines.iter().enumerate().map(|(index, line)| {
        let lead = (index == 0).then_some((PROMPT, prompt));
        div()
            .min_h(px(SMALL_LINE))
            .when(!wrap, |line| line.whitespace_nowrap())
            .child(styled_line(line, lead, cx))
    });
    let command_lines = v_flex()
        .id(call_id(key, "command"))
        .test_support()
        .role(Role::Label)
        .aria_label(command.clone())
        .px(px(12.))
        .py(px(4.))
        .text_left()
        .font_family(mono.clone())
        .children(lines);
    let output = printed.map(|output| {
        div()
            .id(call_id(key, "output"))
            .test_support()
            .role(Role::Label)
            .aria_label(output.text.clone())
            .w_full()
            .child(output_section(
                cards,
                (key, "output"),
                output,
                Inset::Terminal,
                |text| text,
                cx,
            ))
    });
    let no_output = shell.filter(|(shell, _)| shell.text.is_empty()).map(|_| {
        let text = t!("transcript.tool.no_output_shell");
        div()
            .id(call_id(key, "no-output"))
            .test_support()
            .role(Role::Label)
            .aria_label(shared(text.clone()))
            .px(px(12.))
            .pb(px(8.))
            .font_family(mono.clone())
            .text_color(theme.muted_foreground)
            .child(shared(text))
    });
    let status =
        shell_status(row, shell.map(|(shell, _)| shell), cx).map(|(text, color, spinning)| {
            l10n::row(cx)
                .id(call_id(key, "status"))
                .test_support()
                .role(Role::Status)
                .aria_label(shared(text.clone()))
                .px(px(12.))
                .pb(px(8.))
                .gap(px(6.))
                .font_family(mono.clone())
                .text_color(color)
                .when(spinning, |status| {
                    status.child(crate::spinner::spinner(px(12.)).text_color(theme.info))
                })
                .child(shared(text))
        });
    let terminal = v_flex()
        .id(call_id(key, "terminal"))
        .test_support()
        .w_full()
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(head)
        .child(scrolling(
            call_id(key, "terminal-scroll"),
            wrap,
            command_lines,
        ))
        .children(output)
        .children(no_output)
        .children(status);
    v_flex()
        .w_full()
        .gap(px(8.))
        .child(terminal)
        .when(raw, |panels| {
            panels.child(input_panel(cards, key, body, cx)).children(
                body.raw_output
                    .as_ref()
                    .map(|output| result_panel(cards, key, output, true, cx)),
            )
        })
        .into_any_element()
}

/// The status line under the output (`ShellStatus`, `ToolCard.tsx:802-838`):
/// its text, colour and whether it spins; none when there is nothing to say.
fn shell_status(
    row: &ToolRow,
    shell: Option<&ShellOutput>,
    cx: &App,
) -> Option<(String, Hsla, bool)> {
    let theme = cx.theme();
    if row.state == ToolState::Running {
        return Some((
            t!("transcript.tool.status_running").to_string(),
            theme.muted_foreground,
            true,
        ));
    }
    if shell.is_some_and(|shell| shell.timed_out) {
        return Some((
            t!("transcript.tool.status_timed_out").to_string(),
            theme.danger,
            false,
        ));
    }
    if let Some(code) = shell.and_then(|shell| shell.exit_code) {
        let color = if code == 0 {
            theme.success
        } else {
            theme.danger
        };
        return Some((
            t!("transcript.tool.exit_code", code = code).to_string(),
            color,
            false,
        ));
    }
    match row.state {
        ToolState::Failed => Some((
            t!("transcript.tool.status_failed").to_string(),
            theme.danger,
            false,
        )),
        ToolState::NoOutput if row.output.is_none() => Some((
            t!("transcript.tool.status_no_output").to_string(),
            theme.muted_foreground,
            false,
        )),
        _ => None,
    }
}

/// Any other call: its input and result as fields, or the exact payloads
/// under Raw (`GenericToolBody`, `ToolCard.tsx:235-303`).
fn render_generic(
    cards: &ToolCards,
    row: &ToolRow,
    body: &Body,
    result: Option<&Shown>,
    edit: Option<&EditBody>,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let key = &row.key;
    let input = row.arguments.as_object().filter(|input| !input.is_empty());
    let has_result = row.output.is_some() || row.state != ToolState::Done;
    if edit.is_none() && input.is_none() && row.output.is_none() {
        return render_result(cards, row, result, None, cx);
    }
    let raw = cards.raw.contains(key);
    let fields_label = if edit.is_some() {
        t!("transcript.tool.diff").to_string()
    } else {
        t!("transcript.tool.fields").to_string()
    };
    let tabs = view_tabs(key, raw, fields_label, cx);
    let header_label = (!raw && edit.is_none()).then(|| {
        if input.is_some() {
            section_label(
                key,
                "input-label",
                t!("transcript.tool.input").to_string(),
                cx,
            )
        } else {
            section_label(
                key,
                "result-label",
                t!("transcript.tool.result").to_string(),
                cx,
            )
        }
    });
    let header = l10n::row(cx)
        .w_full()
        .min_h(px(24.))
        .items_center()
        .gap(px(8.))
        .map(|header| {
            if header_label.is_some() {
                header.justify_between()
            } else {
                header.justify_end()
            }
        })
        .children(header_label)
        .child(tabs);
    let content = if raw {
        v_flex()
            .w_full()
            .gap(px(8.))
            .child(input_panel(cards, key, body, cx))
            .child(match &body.raw_output {
                Some(output) => result_panel(cards, key, output, true, cx),
                None => render_result(cards, row, None, None, cx),
            })
    } else if let Some(edit) = edit {
        v_flex()
            .w_full()
            .gap(px(8.))
            .child(render_edit(cards, row, edit, cx))
            .when(row.output.is_none() && has_result, |content| {
                content.child(render_result(cards, row, None, None, cx))
            })
    } else {
        let label_width = label_column(input, result, cx);
        let fields = input.map(|input| {
            div()
                .id(call_id(key, "input"))
                .test_support()
                .w_full()
                .child(field_list(
                    &input.iter().collect::<Vec<_>>(),
                    0,
                    Some(label_width),
                    cx,
                ))
        });
        let result_section = (input.is_some() && has_result).then(|| {
            v_flex()
                .w_full()
                .gap(px(4.))
                .child(section_label(
                    key,
                    "result-label",
                    t!("transcript.tool.result").to_string(),
                    cx,
                ))
                .child(render_result(cards, row, result, Some(label_width), cx))
        });
        v_flex()
            .w_full()
            .gap(px(8.))
            .children(fields)
            .children(result_section)
            .when(input.is_none(), |content| {
                content.child(render_result(cards, row, result, Some(label_width), cx))
            })
    };
    v_flex()
        .w_full()
        .gap(px(4.))
        .child(header)
        .child(content)
        .into_any_element()
}

/// "Input" or "Result" (`ToolSectionLabel`: 13 px, medium, muted).
fn section_label(key: &str, part: &str, text: String, cx: &App) -> AnyElement {
    div()
        .id(call_id(key, part))
        .test_support()
        .role(Role::Label)
        .aria_label(shared(text.clone()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(shared(text))
        .into_any_element()
}

/// The label column the input and result fields share, so their values
/// start at one offset, as the official subgrid lines them up: the widest
/// top-level label, within `max-w-48`.
fn label_column(input: Option<&Map<String, Value>>, result: Option<&Shown>, cx: &App) -> Pixels {
    let mut keys: Vec<&str> = input
        .map(|input| input.keys().map(String::as_str).collect())
        .unwrap_or_default();
    match result {
        Some(Shown::Fields(Value::Object(fields))) => {
            keys.extend(fields.keys().map(String::as_str))
        }
        Some(Shown::Error {
            fields: Some(fields),
            ..
        }) => keys.extend(fields.keys().map(String::as_str)),
        _ => {}
    }
    labels_width(keys.into_iter().map(humanize_key), cx)
}

/// The widest of `labels` in the interface face at 13 px, with the cell's
/// padding, within `max-w-48`.
fn labels_width(labels: impl Iterator<Item = String>, cx: &App) -> Pixels {
    let text = cx.text_system();
    let font = text.resolve_font(&gpui_kit::font(cx.theme().font_family.clone()));
    let widest = labels
        .map(|label| {
            label
                .chars()
                .filter_map(|c| text.advance(font, px(SMALL), c).ok())
                .fold(px(0.), |sum, size| sum + size.width)
        })
        .fold(px(0.), |widest, width| widest.max(width));
    (widest + px(2. * CELL_X)).min(px(LABEL_MAX)).ceil()
}

/// What a call returned, or why it has nothing (`ToolResultView`,
/// `ToolCard.tsx:363-411`).
fn render_result(
    cards: &ToolCards,
    row: &ToolRow,
    result: Option<&Shown>,
    label_width: Option<Pixels>,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let key = &row.key;
    let Some(result) = result else {
        return match row.state {
            ToolState::Running => pending_output(row, cx),
            ToolState::Failed => empty_output(
                key,
                t!("transcript.tool.failed_before_output").to_string(),
                cx,
            ),
            ToolState::NoOutput => empty_output(
                key,
                t!("transcript.tool.no_output_recorded").to_string(),
                cx,
            ),
            ToolState::Done => div().into_any_element(),
        };
    };
    match result {
        Shown::Error { message, fields } => {
            v_flex()
                .w_full()
                .gap(px(8.))
                .child(error_box(key, message, cx))
                .children(fields.as_ref().map(|fields| {
                    field_list(&fields.iter().collect::<Vec<_>>(), 0, label_width, cx)
                }))
                .into_any_element()
        }
        Shown::Fields(value) => div()
            .id(call_id(key, "result"))
            .test_support()
            .w_full()
            .child(match value {
                Value::Object(fields) if !fields.is_empty() => {
                    field_list(&fields.iter().collect::<Vec<_>>(), 0, label_width, cx)
                }
                other => value_node(other, 0, None, cx),
            })
            .into_any_element(),
        Shown::Inline(text) => {
            let empty = text.is_empty();
            let shown = if empty {
                shared(t!("transcript.tool.no_output"))
            } else {
                text.clone()
            };
            div()
                .id(call_id(key, "result"))
                .test_support()
                .role(Role::Label)
                .aria_label(shown.clone())
                .w_full()
                .text_start(cx)
                .when(empty, |line| line.text_color(theme.muted_foreground))
                .child(shown)
                .into_any_element()
        }
        Shown::Panel(output) => result_panel(cards, key, output, false, cx),
    }
}

/// `ToolPendingOutput`: a dashed box, "Waiting for output for 3s", and a
/// bar.
fn pending_output(row: &ToolRow, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let text = match row.duration {
        Some(seconds) => t!(
            "transcript.tool.waiting_for",
            duration = tool_duration(seconds)
        ),
        None => t!("transcript.tool.waiting"),
    };
    v_flex()
        .id(call_id(&row.key, "pending"))
        .test_support()
        .role(Role::Status)
        .aria_label(shared(text.clone()))
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_dashed()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .p(px(12.))
        .gap(px(12.))
        .child(
            l10n::row(cx)
                .gap(px(8.))
                .text_size(px(UI))
                .text_color(theme.muted_foreground)
                .child(crate::spinner::spinner(px(16.)).text_color(theme.info))
                .child(shared(text)),
        )
        .child(
            l10n::row(cx)
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(theme.muted)
                .child(
                    div()
                        .h_full()
                        .w(relative(1. / 3.))
                        .rounded_full()
                        .bg(theme.info.opacity(0.7)),
                ),
        )
        .into_any_element()
}

/// `EmptyOutputState`: why a finished call has no output.
fn empty_output(key: &str, text: String, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(call_id(key, "empty"))
        .test_support()
        .role(Role::Status)
        .aria_label(shared(text.clone()))
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_dashed()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .px(px(12.))
        .py(px(8.))
        .text_size(px(UI))
        .text_color(theme.muted_foreground)
        .text_start(cx)
        .child(shared(text))
        .into_any_element()
}

/// A call's failure message (`ToolErrorBox`, `ToolCodePanel.tsx:23-35`).
fn error_box(key: &str, message: &SharedString, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(call_id(key, "error"))
        .test_support()
        .role(Role::Alert)
        .aria_label(message.clone())
        .w_full()
        .max_h(px(240.))
        .overflow_y_scroll()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.danger.opacity(0.3))
        .bg(theme.background.blend(theme.danger.opacity(0.05)))
        .px(px(12.))
        .py(px(8.))
        .text_color(theme.danger)
        .text_start(cx)
        .child(message.clone())
        .into_any_element()
}

/// A file edit's Diff view: the failure, or output that does not confirm
/// the change, above the change as a titled diff panel
/// (`FileEditBody`, `FileEditBody.tsx:16-56`).
fn render_edit(
    cards: &ToolCards,
    row: &ToolRow,
    edit: &EditBody,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let key = &row.key;
    let note = |part: &str, text: String| {
        div()
            .id(call_id(key, part))
            .test_support()
            .role(Role::Label)
            .aria_label(shared(text.clone()))
            .w_full()
            .text_size(px(UI))
            .text_color(theme.muted_foreground)
            .text_start(cx)
            .child(shared(text))
            .into_any_element()
    };
    let output_panel = || {
        edit.output
            .as_ref()
            .map(|output| result_panel(cards, key, output, false, cx))
    };
    let mut parts: Vec<AnyElement> = Vec::new();
    if let Some(error) = &edit.error {
        parts.push(error_box(key, error, cx));
    }
    match &edit.diff {
        None => {
            if row.output.is_some() || row.state == ToolState::Done {
                parts.push(note("no-diff", t!("transcript.tool.no_diff").to_string()));
            }
            if let Some(input) = row.arguments.as_object().filter(|input| !input.is_empty()) {
                parts.push(field_list(&input.iter().collect::<Vec<_>>(), 0, None, cx));
            }
            if edit.error.is_none()
                && edit
                    .output
                    .as_ref()
                    .is_some_and(|output| !output.text.trim().is_empty())
            {
                parts.extend(output_panel());
            }
        }
        Some((diff, text)) => {
            if edit.unconfirmed {
                parts.extend(output_panel());
            }
            if edit.error.is_some() {
                parts.push(note(
                    "unapplied",
                    t!("transcript.tool.not_applied").to_string(),
                ));
            } else if edit.unconfirmed {
                parts.push(note(
                    "unconfirmed",
                    t!("transcript.tool.not_confirmed").to_string(),
                ));
            }
            parts.push(diff_panel(cards, key, diff, text, cx));
        }
    }
    v_flex()
        .w_full()
        .gap(px(8.))
        .children(parts)
        .into_any_element()
}

/// One file's change, titled with its path, its kind of change and its
/// counts (`FileDiffPanel`, `FileEditBody.tsx:66-115`).
fn diff_panel(
    cards: &ToolCards,
    key: &str,
    diff: &EditDiff,
    output: &Output,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let file = &diff.file;
    let mut name = file.path.clone();
    match file.kind {
        FileDiffKind::Add => name.push_str(&t!("transcript.tool.new_file")),
        FileDiffKind::Write => name.push_str(&t!("transcript.tool.whole_file")),
        FileDiffKind::Update => {}
    }
    if diff.per_match {
        name.push_str(&t!("transcript.tool.each_match"));
    }
    let write = file.kind == FileDiffKind::Write;
    if output.text.is_empty() {
        let what = if write {
            t!("transcript.tool.empty_file")
        } else {
            t!("transcript.tool.no_line_changes")
        };
        let line = format!("{name}: {what}");
        let theme = cx.theme();
        return div()
            .id(call_id(key, "diff"))
            .test_support()
            .role(Role::Label)
            .aria_label(shared(line.clone()))
            .text_size(px(UI))
            .text_color(theme.muted_foreground)
            .text_start(cx)
            .child(shared(line))
            .into_any_element();
    }
    let dark = cx.theme().is_dark();
    let (added, removed) = if dark {
        (gpui_kit::rgb(0x05df72), gpui_kit::rgb(0xff6467))
    } else {
        (gpui_kit::rgb(0x00a63e), gpui_kit::rgb(0xe7000b))
    };
    let title = (!file.path.is_empty()).then(|| {
        div()
            .flex()
            .min_w_0()
            .child(div().min_w_0().truncate().child(name))
            .when(file.additions > 0, |title| {
                title.child(
                    div()
                        .flex_shrink_0()
                        .ml(px(8.))
                        .text_color(added)
                        .child(format!("+{}", file.additions)),
                )
            })
            .when(file.removals > 0, |title| {
                title.child(
                    div()
                        .flex_shrink_0()
                        .ml(px(4.))
                        .text_color(removed)
                        .child(format!("-{}", file.removals)),
                )
            })
            .into_any_element()
    });
    let copy = Copy {
        id: call_id(key, "copy-diff"),
        text: output.text.clone(),
        label: if write {
            t!("transcript.tool.copy_file").to_string()
        } else {
            t!("transcript.tool.copy_diff").to_string()
        },
    };
    output_section(
        cards,
        (key, "diff"),
        output,
        Inset::Panel,
        |body| code_panel(cards, key, "diff", title, body, copy, cx),
        cx,
    )
}

/// The Fields / Raw switch (`TabsList` `h-6 p-0.5`, triggers `px-2
/// text-sm`, `ToolCard.tsx:257-267`): a segmented pair on the muted track,
/// the chosen one raised on the page colour.
fn view_tabs(key: &str, raw: bool, fields: String, cx: &Context<TranscriptPage>) -> AnyElement {
    let theme = cx.theme();
    let tab = |index: usize, label: String| {
        let selected = usize::from(raw) == index;
        let tab_key = key.to_owned();
        div()
            .id(call_id(
                key,
                if index == 0 { "tab-fields" } else { "tab-raw" },
            ))
            .test_support()
            .role(Role::Tab)
            .aria_selected(selected)
            .aria_label(shared(label.clone()))
            .h_full()
            .flex()
            .items_center()
            .px(px(8.))
            .rounded(theme.radius)
            .text_size(px(UI))
            .line_height(px(20.))
            .cursor_pointer()
            .map(|tab| {
                if selected {
                    tab.bg(theme.background)
                        .text_color(theme.tab_active_foreground)
                        .shadow_xs()
                } else {
                    tab.text_color(theme.tab_foreground)
                        .hover(|tab| tab.text_color(theme.tab_active_foreground))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_tools(cx, |cards| cards.set_raw(&tab_key, index == 1));
            }))
            .child(label)
    };
    l10n::row(cx)
        .id(call_id(key, "view"))
        .test_support()
        .role(Role::TabList)
        .aria_label(shared(t!("transcript.tool.view")))
        .flex_shrink_0()
        .h(px(24.))
        .p(px(2.))
        .rounded(theme.radius)
        .bg(theme.tokens.tab_bar_segmented)
        .child(tab(0, fields))
        .child(tab(1, t!("transcript.tool.raw").to_string()))
        .into_any_element()
}

/// The Raw view's input: the arguments highlighted as JSON. The official
/// panel draws them whole; past the output preview's limits they preview
/// as output does, so a multi-megabyte call cannot hold up a frame (#68).
fn input_panel(
    cards: &ToolCards,
    key: &str,
    body: &Body,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let copy = Copy {
        id: call_id(key, "copy-input"),
        text: body.input.text.clone(),
        label: t!("transcript.tool.copy_input").to_string(),
    };
    let input = &body.input;
    if !input.preview.truncated {
        return code_panel(
            cards,
            key,
            "input",
            Some(shared(t!("transcript.tool.input")).into_any_element()),
            panel_body(
                call_id(key, "input-scroll"),
                &input.shown,
                input.shown_lines.as_deref(),
                Inset::Panel,
                cx,
            ),
            copy,
            cx,
        );
    }
    output_section(
        cards,
        (key, "input"),
        &body.input,
        Inset::Panel,
        |panel| {
            code_panel(
                cards,
                key,
                "input",
                Some(shared(t!("transcript.tool.input")).into_any_element()),
                panel,
                copy,
                cx,
            )
        },
        cx,
    )
}

/// A result in a code panel under the output preview, titled "Result" in
/// the Raw view; its copy writes the whole output.
fn result_panel(
    cards: &ToolCards,
    key: &str,
    output: &Output,
    titled: bool,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let copy = Copy {
        id: call_id(key, "copy-result"),
        text: output.text.clone(),
        label: t!("transcript.tool.copy_result").to_string(),
    };
    output_section(
        cards,
        (key, "result"),
        output,
        Inset::Panel,
        |body| {
            code_panel(
                cards,
                key,
                "result",
                titled.then(|| shared(t!("transcript.tool.result")).into_any_element()),
                body,
                copy,
                cx,
            )
        },
        cx,
    )
}

/// A code panel with its title, and wrap and copy at the end of its header
/// (`CodePanel`, `ToolCodePanel.tsx:37-67`), around `body`.
fn code_panel(
    cards: &ToolCards,
    key: &str,
    part: &str,
    title: Option<AnyElement>,
    body: AnyElement,
    copy: Copy,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let header = l10n::row(cx)
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.8))
        .px(px(12.))
        .py(px(8.))
        .text_color(theme.muted_foreground)
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .children(title),
        )
        .child(
            l10n::row(cx)
                .flex_shrink_0()
                .my(px(-4.))
                .me(px(-4.), cx)
                .gap(px(8.))
                .child(wrap_button(call_id(key, &format!("{part}-wrap")), cx))
                .child(copy_button(cards, copy.clone(), None, cx)),
        );
    v_flex()
        .id(call_id(key, part))
        .test_support()
        .role(Role::Label)
        .aria_label(copy.text)
        .w_full()
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(header)
        .child(body)
        .into_any_element()
}

/// Where a panel's text sits: a code panel's `p-4`, or the terminal's
/// `px-3 pb-2` (`TERMINAL_PRE_CLASS`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inset {
    Panel,
    Terminal,
}

impl Inset {
    fn apply(self, text: Div) -> Div {
        match self {
            Self::Panel => text.p(px(16.)),
            Self::Terminal => text.px(px(12.)).pb(px(8.)),
        }
    }

    fn sides(self) -> Pixels {
        match self {
            Self::Panel => px(16.),
            Self::Terminal => px(12.),
        }
    }
}

/// A panel's text, all of it drawn: its lines highlighted, or as it is;
/// wrapped, or scrolling sideways.
fn panel_body(
    id: SharedString,
    text: &SharedString,
    lines: Option<&[HighlightedLine]>,
    inset: Inset,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let wrap = CodeWrap::get(cx);
    scrolling(
        id,
        wrap,
        inset
            .apply(div())
            .text_left()
            .font_family(theme.mono_font_family.clone())
            .text_color(theme.foreground)
            .when(!wrap, |text| text.whitespace_nowrap())
            .map(|panel| match lines {
                Some(lines) => panel.child(v_flex().children(lines.iter().map(|line| {
                    div()
                        .min_h(px(SMALL_LINE))
                        .child(styled_line(line, None, cx))
                }))),
                None => panel.child(text.clone()),
            }),
    )
}

/// A tool output under its preview rules (`OutputSection`,
/// `ToolCodePanel.tsx:213-283`): output that fits shows whole, at most
/// 36rem tall; longer output shows its preview 20rem tall over a fade,
/// with the bar that says what it hides and expands it. Expanded, the
/// whole output shows in a full view 36rem tall that draws only the lines
/// in sight. `frame` puts the text in its panel.
fn output_section(
    cards: &ToolCards,
    (key, part): (&str, &str),
    output: &Output,
    inset: Inset,
    frame: impl FnOnce(AnyElement) -> AnyElement,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let id = |name: &str| call_id(key, &format!("{part}-{name}"));
    if !output.preview.truncated {
        return div()
            .id(id("section"))
            .w_full()
            .max_h(px(large::FULL_HEIGHT))
            .overflow_y_scroll()
            .child(frame(panel_body(
                id("scroll"),
                &output.shown,
                output.shown_lines.as_deref(),
                inset,
                cx,
            )))
            .into_any_element();
    }
    let fold = format!("output:{key}:{part}");
    let open = cards.is_open(&fold);
    let panel = if open {
        let rows = output.rows();
        let state = cards.list(&fold, rows.len());
        let look = large::Look {
            font: theme.mono_font_family.clone(),
            size: px(SMALL),
            line: px(SMALL_LINE),
            color: theme.foreground,
            wrap: CodeWrap::get(cx),
            inset: inset.sides(),
            right: false,
        };
        div()
            .w_full()
            .child(frame(large::full_view(id("full"), rows, state, look)))
    } else {
        let background = theme.background;
        div()
            .relative()
            .w_full()
            .max_h(px(large::PREVIEW_HEIGHT))
            .overflow_hidden()
            .rounded(px(6.))
            .child(frame(panel_body(
                id("scroll"),
                &output.shown,
                output.shown_lines.as_deref(),
                inset,
                cx,
            )))
            .child(
                div()
                    .absolute()
                    .left(px(1.))
                    .right(px(1.))
                    .bottom(px(1.))
                    .h(px(large::PREVIEW_FADE))
                    .rounded_b(px(6.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(background.opacity(0.), 0.),
                        linear_color_stop(background, 1.),
                    )),
            )
    };
    let stats = output.preview.stats(open);
    let toggle = fold.clone();
    let bar = l10n::row(cx)
        .id(id("bar"))
        .test_support()
        .role(Role::Status)
        .aria_label(shared(stats.clone()))
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .px(px(12.))
        .py(px(8.))
        .text_color(theme.muted_foreground)
        .child(div().flex_1().min_w_0().text_start(cx).child(shared(stats)))
        .child(
            large::toggle_button(id("toggle"), open)
                .flex_shrink_0()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.change_tools(cx, |cards| {
                        cards.toggle(&toggle);
                    });
                })),
        );
    v_flex()
        .w_full()
        .gap(px(8.))
        .child(panel)
        .child(bar)
        .into_any_element()
}

/// Text that wraps, or, with wrap off, keeps its lines and scrolls
/// sideways. Code reads left to right in either language.
fn scrolling(id: SharedString, wrap: bool, content: impl IntoElement) -> AnyElement {
    div()
        .id(id)
        .flex()
        .w_full()
        .when(!wrap, |area| area.overflow_x_scroll())
        .child(
            div()
                .flex()
                .flex_col()
                .when(wrap, |content| content.flex_1().min_w_0())
                .when(!wrap, |content| content.flex_none())
                .child(content),
        )
        .into_any_element()
}

/// The wrap toggle (`WrapTextButton`): one setting for every panel.
fn wrap_button(id: SharedString, cx: &Context<TranscriptPage>) -> AnyElement {
    let theme = cx.theme();
    let wrap = CodeWrap::get(cx);
    let label = if wrap {
        t!("transcript.tool.wrap_disable")
    } else {
        t!("transcript.tool.wrap_enable")
    };
    // The icon goes in as a child: a button's own icon takes the button's
    // size step, and the official one is 14px in a 24px button.
    Button::new(id)
        .ghost()
        .xsmall()
        .size(px(24.))
        .child(lucide("text-wrap").size(px(14.)))
        .text_color(if wrap {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .toggled(wrap)
        .accessibility_label(shared(label.clone()))
        .tooltip(shared(label))
        .on_click(cx.listener(move |this, _, window, cx| {
            // One choice for every code block and panel, which the app
            // stores (`codeWrapPreferences.ts`, D11-2).
            cx.set_global(CodeWrap(!wrap));
            this.change_tools(cx, |_| {});
            window.refresh();
        }))
        .into_any_element()
}

/// A copy button (`CopyTextButton`): writes `copy.text` as it is, and
/// shows a check for 2 s; `caption` sits beside the icon when several
/// copy buttons share a row.
fn copy_button(
    cards: &ToolCards,
    copy: Copy,
    caption: Option<String>,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let copied = cards.copied.as_ref() == Some(&copy.id);
    let label = if copied {
        t!("transcript.tool.copied").to_string()
    } else {
        copy.label
    };
    let icon = Icon::new(if copied {
        IconName::Check
    } else {
        IconName::Copy
    })
    .size(px(14.));
    let id = copy.id.clone();
    let text = copy.text;
    let button = Button::new(copy.id)
        .ghost()
        .xsmall()
        .child(icon)
        .text_color(theme.muted_foreground)
        .accessibility_label(shared(label.clone()))
        .tooltip(shared(label))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            this.tool_copied(id.clone(), cx);
        }));
    match caption {
        Some(caption) => button
            .h(px(24.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(4.))
            .child(shared(caption))
            .text_size(px(SMALL))
            .into_any_element(),
        None => button.size(px(24.)).into_any_element(),
    }
}

/// A list of fields: framed as a table at the top, plain label and value
/// pairs inside it (`FieldList`, `ToolValueView.tsx:82-121`).
fn field_list(
    entries: &[(&String, &Value)],
    depth: usize,
    label_width: Option<Pixels>,
    cx: &App,
) -> AnyElement {
    field_rows(entries, entries.len(), depth, label_width, cx)
}

/// [`field_list`] given only the first rows of `total`, so a long list is
/// not gathered whole on every frame.
fn field_rows(
    entries: &[(&String, &Value)],
    total: usize,
    depth: usize,
    label_width: Option<Pixels>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    if entries.is_empty() {
        return none_value(cx);
    }
    let shown = &entries[..entries.len().min(MAX_LIST_ROWS)];
    let hidden = total - shown.len();
    let framed = depth == 0;
    let width = label_width
        .unwrap_or_else(|| labels_width(shown.iter().map(|(key, _)| humanize_key(key)), cx));
    let rows = shown.iter().enumerate().map(|(index, (key, value))| {
        let term = div()
            .flex_shrink_0()
            .w(if framed {
                width
            } else {
                width - px(2. * CELL_X)
            })
            .text_color(theme.muted_foreground)
            .text_start(cx)
            .when(framed, |term| {
                term.bg(theme.muted.opacity(0.3)).px(px(CELL_X)).py(px(4.))
            })
            .child(humanize_key(key));
        let detail = div()
            .flex_1()
            .min_w_0()
            .text_start(cx)
            .when(framed, |detail| detail.px(px(CELL_X)).py(px(4.)))
            .child(value_node(value, depth + 1, Some(key.as_str()), cx));
        div()
            .flex()
            .flex_row_dir(cx)
            .w_full()
            .when(!framed, |row| row.gap(px(16.)))
            .when(framed && index > 0, |row| {
                row.border_t_1().border_color(theme.border)
            })
            .child(term)
            .child(detail)
    });
    v_flex()
        .w_full()
        .child(
            v_flex()
                .w_full()
                .when(framed, |list| {
                    list.overflow_hidden()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border)
                })
                .when(!framed, |list| list.gap(px(4.)))
                .children(rows),
        )
        .when(hidden > 0, |list| {
            list.child(
                div()
                    .mt(px(4.))
                    .text_color(theme.muted_foreground)
                    .text_start(cx)
                    .child(shared(t!("transcript.tool.list_more", count = hidden))),
            )
        })
        .into_any_element()
}

fn none_value(cx: &App) -> AnyElement {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(shared(t!("transcript.tool.none")))
        .into_any_element()
}

/// One JSON value as the official field view shows it (`ValueNode`,
/// `ToolValueView.tsx:50-73`).
fn value_node(value: &Value, depth: usize, key: Option<&str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match value {
        Value::Null => none_value(cx),
        Value::Bool(yes) => div()
            .child(shared(if *yes {
                t!("transcript.tool.yes")
            } else {
                t!("transcript.tool.no")
            }))
            .into_any_element(),
        Value::Number(number) => div().child(number.to_string()).into_any_element(),
        Value::String(text) => string_value(text, key, cx),
        Value::Array(items) => {
            if items.is_empty() {
                return none_value(cx);
            }
            let chips = items.len() <= MAX_INLINE_CHIPS
                && items.iter().all(|item| match item {
                    Value::Number(_) => true,
                    Value::String(text) => {
                        !text.is_empty() && text.chars().count() <= CHIP_MAX_CHARS
                    }
                    _ => false,
                });
            if chips {
                return div()
                    .flex()
                    .flex_row_dir(cx)
                    .flex_wrap()
                    .gap(px(4.))
                    .children(items.iter().map(|item| {
                        let text = match item {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        };
                        div()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .child(text)
                    }))
                    .into_any_element();
            }
            if depth >= MAX_FIELD_DEPTH {
                return compact_json(value, cx);
            }
            let keys: Vec<String> = (1..=items.len().min(MAX_LIST_ROWS))
                .map(|index| index.to_string())
                .collect();
            let entries: Vec<(&String, &Value)> = keys.iter().zip(items.iter()).collect();
            field_rows(&entries, items.len(), depth, None, cx)
        }
        Value::Object(fields) => {
            if depth >= MAX_FIELD_DEPTH {
                return compact_json(value, cx);
            }
            field_list(&fields.iter().collect::<Vec<_>>(), depth, None, cx)
        }
    }
}

fn compact_json(value: &Value, cx: &App) -> AnyElement {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .child(value.to_string())
        .into_any_element()
}

/// `StringValue`: long or multi-line text in a box (prose as text), single
/// tokens such as paths in the code face, the rest as it is.
fn string_value(text: &str, key: Option<&str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    if text.is_empty() {
        return none_value(cx);
    }
    if text.contains('\n') || text.chars().count() > INLINE_STRING_MAX_CHARS {
        if is_prose(text, key) {
            return div().child(text.to_owned()).into_any_element();
        }
        return div()
            .w_full()
            .max_h(px(240.))
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.3))
            .px(px(10.))
            .py(px(6.))
            .text_left()
            .font_family(theme.mono_font_family.clone())
            // A closing line break ends the last line, as in a `pre`; it
            // does not open an empty one.
            // The box shows about 14 lines: past the output preview's length
            // nothing more could show, so no more is laid out.
            .child({
                let text = text.strip_suffix('\n').unwrap_or(text);
                text[..large::utf16_prefix(text, large::PREVIEW_CHARS)].to_owned()
            })
            .into_any_element();
    }
    let token = !text.chars().any(char::is_whitespace)
        && text
            .chars()
            .any(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | '_' | ':' | '-'));
    div()
        .when(token, |value| {
            value.font_family(theme.mono_font_family.clone())
        })
        .child(text.to_owned())
        .into_any_element()
}

/// `isProseText` (`lib/toolValue.ts`): long text under a prose key such as
/// `description` that is not data.
fn is_prose(text: &str, key: Option<&str>) -> bool {
    const PROSE: [&str; 5] = ["body", "comment", "description", "note", "summary"];
    const CODE: [&str; 26] = [
        "cmd",
        "code",
        "command",
        "content",
        "contents",
        "diff",
        "html",
        "json",
        "log",
        "logs",
        "output",
        "patch",
        "pattern",
        "query",
        "regex",
        "script",
        "source",
        "sql",
        "stack",
        "stderr",
        "stdout",
        "str",
        "string",
        "traceback",
        "xml",
        "yaml",
    ];
    let Some(key) = key else {
        return false;
    };
    let words: Vec<String> = humanize_key(key)
        .split(' ')
        .map(str::to_lowercase)
        .collect();
    let has = |list: &[&str], word: &str| {
        let forms = [
            Some(word.to_owned()),
            word.strip_suffix('s').map(str::to_owned),
            word.strip_suffix("es").map(str::to_owned),
            word.strip_suffix("ies").map(|stem| format!("{stem}y")),
        ];
        forms
            .iter()
            .flatten()
            .any(|form| list.contains(&form.as_str()))
    };
    if !words.iter().any(|word| has(&PROSE, word)) || words.iter().any(|word| has(&CODE, word)) {
        return false;
    }
    let start = text.trim_start();
    !(start.starts_with('{')
        || start.starts_with("<?xml")
        || start.to_lowercase().starts_with("<!doctype")
        || (start.starts_with('[') && serde_json::from_str::<Value>(start).is_ok()))
}
