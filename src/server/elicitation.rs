//! Elicitations: an agent's request that the viewer decide something, as
//! `response.elicitation_request` events and the snapshot's
//! `pending_elicitations` carry it (`lib/sse.ts:1056-1204` at v0.24.0), and
//! the verdict sent back (`POST /v1/sessions/{id}/elicitations/{eid}/resolve`,
//! `routes_elicitations.py:74-141`).

use serde_json::Value;

/// One elicitation request, with the fields the approval card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElicitationRequest {
    pub id: String,
    pub message: String,
    /// The hook phase, as `tool_call`; empty when the server sent none.
    pub phase: String,
    /// The policy that asked, as `require_os_approval`; empty when none.
    pub policy_name: String,
    /// The gated value as the server previews it, at most 1024 characters.
    pub content_preview: String,
    /// The sub-agent session a prompt mirrored into its ancestors belongs to.
    pub target_session_id: Option<String>,
    /// Whether it asks only to approve or reject: no question form, option
    /// buttons, schema form, plan review, Codex command, external page or
    /// native delivery, each as the official card tests it (the binary
    /// fallback of `ApprovalCard`, `ApprovalCard.tsx:502-546`;
    /// `askUserQuestionPayloadOf` and `exitPlanModePlan`,
    /// `lib/askUserQuestion.ts:75-197`; `schemaFields`,
    /// `ElicitationSchemaForm.tsx:67-85`).
    pub binary: bool,
    /// The questions of a question prompt (`params.ask_user_question`, else
    /// an `AskUserQuestion({...})` preview), in order, at least one; `None`
    /// for any other kind (`askUserQuestionPayloadOf`, `lib/askUserQuestion.ts:75-184`).
    pub questions: Option<Vec<Question>>,
}

/// One question of a question prompt, as Claude Code's `AskUserQuestion`
/// tool and the Pi and OpenCode bridges send it (`ClaudeQuestion`,
/// `lib/askUserQuestion.ts:33-61`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The bridge's id for it (Pi sends `"0"`), when it sent one.
    pub id: Option<String>,
    pub question: String,
    /// The short category chip, empty when none.
    pub header: String,
    pub options: Vec<QuestionOption>,
    /// Checkboxes rather than radios.
    pub multi_select: bool,
    /// Whether an own answer may be typed (`isOther`, on unless `false`).
    pub own_answer: bool,
    /// An answer never shown back nor kept (`isSecret`).
    pub secret: bool,
    /// Editable text, its default, whose exact contents are the answer
    /// (`textInput`): the own-answer row starts chosen with it.
    pub text_input: Option<String>,
}

/// One offered answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    /// The muted line under the label, empty when none.
    pub description: String,
}

impl Question {
    /// The key its answer goes under in the resolve body: its id, else its
    /// text (`questionKey`, `AskUserQuestionForm.tsx:136-138`).
    pub fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.question)
    }

    /// Reads one question. A preview's question needs its text and a
    /// labelled option (`parseAskUserQuestionPreview`); the structured
    /// payload is taken as the server normalised it, so a Pi input
    /// question keeps its empty options and shows only its own answer
    /// (`castAskUserQuestionPayload`, `pi_extension_ui.py:100-127`).
    fn from_json(json: &Value, preview: bool) -> Option<Self> {
        let question = json["question"].as_str().unwrap_or_default();
        if preview && question.is_empty() {
            return None;
        }
        let options: Vec<QuestionOption> = json["options"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|option| match option {
                Value::String(label) if !label.is_empty() => Some(QuestionOption {
                    label: label.clone(),
                    description: String::new(),
                }),
                option => Some(QuestionOption {
                    label: option["label"]
                        .as_str()
                        .filter(|l| !l.is_empty())?
                        .to_owned(),
                    description: option["description"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                }),
            })
            .collect();
        if preview && options.is_empty() {
            return None;
        }
        Some(Self {
            id: json["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            question: question.to_owned(),
            header: json["header"].as_str().unwrap_or_default().to_owned(),
            options,
            multi_select: json["multiSelect"] == Value::Bool(true),
            own_answer: json["isOther"] != Value::Bool(false),
            secret: json["isSecret"] == Value::Bool(true),
            text_input: json["textInput"].is_object().then(|| {
                json["textInput"]["default"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            }),
        })
    }
}

/// The questions of a payload `{"questions": [...]}`, the ones the form can
/// draw.
fn questions_of(payload: &Value, preview: bool) -> Vec<Question> {
    payload["questions"]
        .as_array()
        .map(|questions| {
            questions
                .iter()
                .filter(|question| question.is_object())
                .filter_map(|question| Question::from_json(question, preview))
                .collect()
        })
        .unwrap_or_default()
}

/// The payload of an `AskUserQuestion({...})` preview with at least one
/// question the form can draw (`parseAskUserQuestionPreview`,
/// `lib/askUserQuestion.ts:109-166`).
fn preview_questions(preview: &str) -> Option<Vec<Question>> {
    let json = preview
        .strip_prefix("AskUserQuestion(")
        .and_then(|rest| rest.strip_suffix(')'))?;
    let payload = serde_json::from_str::<Value>(json).ok()?;
    let questions = questions_of(&payload, true);
    (!questions.is_empty()).then_some(questions)
}

impl ElicitationRequest {
    /// Reads a `response.elicitation_request` object, from the stream or
    /// from the snapshot's `pending_elicitations`.
    pub fn from_event(json: &Value) -> Option<Self> {
        let id = json["elicitation_id"]
            .as_str()
            .filter(|id| !id.is_empty())?;
        let params = &json["params"];
        let text = |key: &str| params[key].as_str().unwrap_or_default().to_owned();
        let phase = text("phase");
        let has_fields = params["requestedSchema"]["properties"]
            .as_object()
            .is_some_and(|properties| properties.values().any(|p| p.is_object() || p.is_array()));
        let plan = params["exit_plan_mode"]["plan"]
            .as_str()
            .is_some_and(|plan| !plan.is_empty());
        let questions = Some(questions_of(&params["ask_user_question"], false))
            .filter(|questions| !questions.is_empty())
            .or_else(|| {
                params["content_preview"]
                    .as_str()
                    .and_then(preview_questions)
            });
        let question = questions.is_some();
        let codex = phase == "codex_command_approval"
            && params["command"].as_str().is_some_and(|c| !c.is_empty());
        let external = params["url"]
            .as_str()
            .is_some_and(|url| !url.is_empty() && !url.starts_with("/approve/"));
        let binary = !question
            && !truthy(&params["native_delivery"])
            && !has_fields
            && !plan
            && !codex
            && !external;
        Some(Self {
            id: id.to_owned(),
            message: text("message"),
            phase,
            policy_name: text("policy_name"),
            content_preview: text("content_preview"),
            target_session_id: params["target_session_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            binary,
            questions,
        })
    }
}

/// Whether a value counts as set where the official client tests it
/// (JavaScript truthiness).
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(set) => *set,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// How the server says an elicitation was settled, from a
/// `response.elicitation_resolved` event (`server/schemas.py:5617-5657`). As
/// the official client reads it, an action counts only when it is a verdict,
/// and a reason only when there is none (`lib/sse.ts:1206-1220`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElicitationResolution {
    pub id: String,
    pub settled: Settled,
}

/// What a resolution says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// Someone chose Approve or Reject.
    Verdict(Verdict),
    /// Someone dismissed it without deciding.
    Cancelled,
    /// Nobody answered before the agent stopped waiting
    /// (`reason: "unanswered"`).
    Unanswered,
    /// Settled, with no verdict given.
    Unknown,
}

impl ElicitationResolution {
    pub fn from_event(json: &Value) -> Option<Self> {
        let id = json["elicitation_id"]
            .as_str()
            .filter(|id| !id.is_empty())?;
        let settled = match json["action"].as_str() {
            Some("accept") => Settled::Verdict(Verdict::Accept),
            Some("decline") => Settled::Verdict(Verdict::Decline),
            Some("cancel") => Settled::Cancelled,
            _ if json["reason"].as_str() == Some("unanswered") => Settled::Unanswered,
            _ => Settled::Unknown,
        };
        Some(Self {
            id: id.to_owned(),
            settled,
        })
    }
}

/// The viewer's answer to a binary approval: **Approve** or **Reject**.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    Decline,
}

impl Verdict {
    /// The resolve body's `action`.
    pub fn action(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::ElicitationRequest;

    fn binary(params: Value) -> bool {
        let mut base = json!({
            "mode": "url",
            "message": "Agent wants to call sys_os_shell('ls'). Approve?",
            "requestedSchema": {},
            "phase": "tool_call",
            "policy_name": "require_os_approval",
            "content_preview": "{\"command\": \"ls\"}",
            "url": "/approve/s/elicit_1"
        });
        for (key, value) in params.as_object().unwrap() {
            base[key] = value.clone();
        }
        let event = json!({"elicitation_id": "elicit_1", "params": base});
        ElicitationRequest::from_event(&event).unwrap().binary
    }

    fn questions(params: Value) -> Option<usize> {
        let event = json!({"elicitation_id": "elicit_1", "params": params});
        ElicitationRequest::from_event(&event)
            .unwrap()
            .questions
            .map(|questions| questions.len())
    }

    #[test]
    fn a_prompt_with_no_question_to_draw_is_not_a_question_prompt() {
        let one = json!({"questions": [{"question": "Which?", "options": [{"label": "A"}]}]});
        assert_eq!(
            questions(json!({"ask_user_question": one.clone()})),
            Some(1)
        );
        assert_eq!(
            questions(json!({"ask_user_question": {"questions": []}})),
            None
        );
        assert_eq!(
            questions(json!({"ask_user_question": {"questions": [null, 2]}})),
            None
        );
        let preview = format!("AskUserQuestion({one})");
        assert_eq!(
            questions(json!({
                "ask_user_question": {"questions": []},
                "content_preview": preview,
            })),
            Some(1),
            "an empty structured list falls back to the preview"
        );
    }

    #[test]
    fn only_a_request_the_official_card_draws_as_approve_or_reject_is_binary() {
        assert!(binary(json!({})));
        assert!(binary(json!({"exit_plan_mode": {"plan": ""}})));
        assert!(binary(json!({"exit_plan_mode": {"allowedPrompts": []}})));
        assert!(!binary(json!({"exit_plan_mode": {"plan": "# Plan"}})));
        assert!(binary(json!({"ask_user_question": {"header": "x"}})));
        assert!(binary(json!({"ask_user_question": [{"questions": []}]})));
        assert!(binary(json!({"ask_user_question": {"questions": []}})));
        assert!(binary(
            json!({"ask_user_question": {"questions": [1, "x"]}})
        ));
        let question = r#"AskUserQuestion({"questions": [{"question": "Which?", "options": [{"label": "A"}]}]})"#;
        assert!(!binary(json!({"content_preview": question})));
        let unusable = r#"AskUserQuestion({"questions": [{"question": "Which?", "options": []}]})"#;
        assert!(binary(json!({"content_preview": unusable})));
        assert!(binary(
            json!({"content_preview": "AskUserQuestion({\"questions\": [{\"quest"})
        ));
        assert!(binary(
            json!({"requestedSchema": {"properties": {"note": "text"}}})
        ));
        assert!(!binary(
            json!({"requestedSchema": {"properties": {"answer": {"enum": ["y"]}}}})
        ));
        assert!(binary(json!({"native_delivery": false})));
        assert!(binary(json!({"native_delivery": ""})));
        assert!(!binary(json!({"native_delivery": {"kind": "kiro"}})));
        assert!(!binary(json!({"url": "https://example.com/oauth"})));
        assert!(binary(
            json!({"phase": "codex_command_approval", "command": ""})
        ));
        assert!(!binary(
            json!({"phase": "codex_command_approval", "command": "ls"})
        ));
    }
}
