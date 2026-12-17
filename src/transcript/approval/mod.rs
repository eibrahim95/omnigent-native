//! A binary tool approval in the transcript: the session's own pending
//! tool call that waits for **Approve** or **Reject** (`ApprovalCard`'s
//! binary mode, `components/blocks/ApprovalCard.tsx` at v0.24.0), or a
//! question prompt that waits for the viewer's answers
//! (`AskUserQuestionForm.tsx`): both follow the same lifecycle.
//!
//! The viewer's choice shows at once as a provisional verdict and is sent
//! on a thread of its own ([`send`]). A failed send brings the pending card
//! back unless the server has settled it. The server's first settlement is
//! final: it supersedes the viewer's verdict, except that one without a
//! verdict leaves a verdict the viewer sent standing, and later settlements
//! or requests for the same approval change nothing (spec #18).

mod send;
pub(super) mod view;

use serde_json::Value;

pub use crate::server::elicitation::Verdict;
use crate::server::elicitation::{ElicitationRequest, ElicitationResolution, Question, Settled};
pub use send::Sends;

/// A question prompt's answers as the resolve body's `content` carries
/// them: a string, or an array of labels for a multi-select question, by
/// question key.
pub type Content = serde_json::Map<String, Value>;

/// One approval card.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    request: ElicitationRequest,
    /// Where it arrived: the number of transcript items before it.
    at: usize,
    /// Whether it stands alone rather than in the turn it arrived in: one
    /// read from the snapshot, asked before its turn, or with no turn under
    /// way (`blockStream.ts:919-960`).
    own: bool,
    /// The viewer's verdict: sending, then sent.
    local: Option<Local>,
    /// How the server first settled it.
    settled: Option<Settled>,
    /// A question prompt's form and the viewer's answers so far.
    form: Option<Box<Form>>,
    /// The answers the viewer submitted, while that submission stands.
    submitted: Option<Content>,
    /// The sub-agent session that asked, for a prompt mirrored from one.
    requester: Option<String>,
    /// That sub-agent's name, once the sub-agent tree knows it.
    requester_label: Option<String>,
}

/// A question prompt's form: one question shown at a time, with the
/// viewer's answers to each kept across steps (`AskUserQuestionForm.tsx`).
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    questions: Vec<Question>,
    answers: Vec<Answer>,
    step: usize,
    /// The steps shown so far, so Submit's `↵` hint waits for them all.
    seen: Vec<bool>,
}

/// The viewer's answer to one question so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// The chosen options' labels: at most one for a single-select question.
    pub chosen: Vec<String>,
    /// Whether the own-answer row is chosen.
    pub own: bool,
    /// What was typed in the own-answer row.
    pub text: String,
}

impl Answer {
    /// The answer a question starts on.
    fn initial(question: &Question) -> Self {
        Self {
            chosen: match question.options.first() {
                Some(first) if !question.multi_select => vec![first.label.clone()],
                _ => Vec::new(),
            },
            own: question.text_input.is_some(),
            text: question.text_input.clone().unwrap_or_default(),
        }
    }
}

impl Form {
    /// A fresh form, or none without a question to ask: a single-select
    /// question starts on its first option, a multi-select one on none, a
    /// `textInput` one on its own answer with the default text
    /// (`initialAnswers`, `AskUserQuestionForm.tsx:116-128`).
    fn new(questions: Vec<Question>) -> Option<Self> {
        if questions.is_empty() {
            return None;
        }
        let answers = questions.iter().map(Answer::initial).collect();
        let mut seen = vec![false; questions.len()];
        if let Some(first) = seen.first_mut() {
            *first = true;
        }
        Some(Self {
            questions,
            answers,
            step: 0,
            seen,
        })
    }

    /// Puts each secret question back on its first answer, so what the
    /// viewer typed or picked for it is not kept (`AskUserQuestionForm.tsx:223-238`).
    fn forget_secrets(&mut self) {
        for (question, answer) in self.questions.iter().zip(&mut self.answers) {
            if question.secret {
                *answer = Answer::initial(question);
            }
        }
    }

    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    /// The step shown, from 0.
    pub fn step(&self) -> usize {
        self.step
    }

    pub fn answer(&self, index: usize) -> &Answer {
        &self.answers[index]
    }

    /// Whether every step has been shown since the form (re)opened.
    pub fn all_seen(&self) -> bool {
        self.seen.iter().all(|seen| *seen)
    }

    /// The first question still without an answer, which keeps Submit
    /// disabled.
    pub fn first_unanswered(&self) -> Option<usize> {
        (0..self.questions.len()).find(|&index| self.value(index).is_none())
    }

    /// The answer to question `index` as it would be sent, or none while it
    /// has none: the chosen label or the trimmed own text for a
    /// single-select question (raw for `textInput`), the chosen labels plus
    /// the trimmed own text for a multi-select one (`answerForQuestion`,
    /// `AskUserQuestionForm.tsx:79-98`).
    pub fn value(&self, index: usize) -> Option<Value> {
        let question = &self.questions[index];
        let answer = &self.answers[index];
        let own = answer.text.trim();
        if question.multi_select {
            let mut all = answer.chosen.clone();
            if answer.own && !own.is_empty() && !all.iter().any(|label| label == own) {
                all.push(own.to_owned());
            }
            return (!all.is_empty()).then(|| Value::from(all));
        }
        if answer.own {
            if question.text_input.is_some() {
                return Some(Value::from(answer.text.clone()));
            }
            return (!own.is_empty()).then(|| Value::from(own));
        }
        answer
            .chosen
            .first()
            .filter(|label| !label.is_empty())
            .map(|label| Value::from(label.clone()))
    }

    /// Every answer, by question key, once all are given.
    fn content(&self) -> Option<Content> {
        if self.questions.is_empty() {
            return None;
        }
        (0..self.questions.len())
            .map(|index| {
                self.value(index)
                    .map(|value| (self.questions[index].key().to_owned(), value))
            })
            .collect()
    }

    /// What Enter does: submits once every question is answered and has
    /// been shown, else shows the next step, or from the last one the
    /// first question without an answer or not yet shown (`handleKey`,
    /// `AskUserQuestionForm.tsx:399-426`).
    pub fn enter(&self) -> Option<Enter> {
        let unanswered = self.first_unanswered();
        if unanswered.is_none() && self.all_seen() {
            return Some(Enter::Submit);
        }
        let next = if self.step + 1 >= self.questions.len() {
            unanswered.or_else(|| self.seen.iter().position(|seen| !seen))?
        } else {
            self.step + 1
        };
        (next != self.step).then_some(Enter::Go(next))
    }

    fn go(&mut self, step: usize) {
        if step < self.questions.len() {
            self.step = step;
            self.seen[step] = true;
        }
    }

    /// The form is shown afresh at the step it was on: the steps count as
    /// unseen again but that one, as the official form remounts.
    fn reopen(&mut self) {
        for (index, seen) in self.seen.iter_mut().enumerate() {
            *seen = index == self.step;
        }
    }
}

/// What Enter does on a question form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter {
    Submit,
    Go(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Local {
    Sending(Verdict),
    Sent(Verdict),
}

/// How an approval ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Verdict(Verdict),
    /// Dismissed without a decision.
    Cancelled,
    /// Nobody answered before the agent stopped waiting.
    Expired,
    /// Settled outside this view, with no verdict given.
    Elsewhere,
}

/// Who a question prompt's pending title names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionTitle {
    Claude,
    Antigravity,
    Codex,
    Cursor,
    Pi,
    Devin,
    /// A workflow's question: its message names the task.
    Message,
}

/// What the card shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Waiting, with Approve and Reject.
    Pending,
    Responded(Outcome),
}

impl Approval {
    pub fn id(&self) -> &str {
        &self.request.id
    }

    /// The sub-agent session that asked, for a prompt mirrored from one.
    pub fn requester(&self) -> Option<&str> {
        self.requester.as_deref()
    }

    /// The name of the sub-agent that asked, when known.
    pub fn requester_label(&self) -> Option<&str> {
        self.requester_label.as_deref()
    }

    pub fn message(&self) -> &str {
        &self.request.message
    }

    /// Where it arrived: the number of transcript items before it.
    pub fn at(&self) -> usize {
        self.at
    }

    /// Whether it stands alone rather than in the turn it arrived in. A
    /// question prompt always does: the viewer's answer is their own
    /// contribution, so it splits the turn rather than folding into its
    /// work (`isUserInputElicitation`, `lib/askUserQuestion.ts:199-215`).
    pub fn stands_alone(&self) -> bool {
        self.own || self.form.is_some()
    }

    /// The question form, for a question prompt.
    pub fn form(&self) -> Option<&Form> {
        self.form.as_deref()
    }

    /// The pending title of a question prompt: the asking product's, or
    /// a workflow's own message (`questionPromptTitle`,
    /// `ApprovalCard.tsx:99-139`). `None` means the default, "Claude has
    /// questions".
    pub fn question_title(&self) -> QuestionTitle {
        let (policy, phase) = (
            self.request.policy_name.as_str(),
            self.request.phase.as_str(),
        );
        if phase == "workflow_request_input" && !self.request.message.is_empty() {
            return QuestionTitle::Message;
        }
        const PRODUCTS: [(&str, QuestionTitle); 5] = [
            ("agy_", QuestionTitle::Antigravity),
            ("codex_", QuestionTitle::Codex),
            ("cursor_", QuestionTitle::Cursor),
            ("pi_", QuestionTitle::Pi),
            ("devin_", QuestionTitle::Devin),
        ];
        PRODUCTS
            .iter()
            .find(|(prefix, _)| policy.starts_with(prefix) || phase.starts_with(prefix))
            .map_or(QuestionTitle::Claude, |(_, title)| *title)
    }

    /// The answers the viewer submitted, one line per question (the
    /// question, then its answer, a multi-select one joined with `", "`),
    /// while the card reads as accepted by that submission. A secret answer
    /// reads as `None`.
    pub fn submitted_lines(&self) -> Option<Vec<(String, Option<String>)>> {
        let (form, content) = (self.form.as_ref()?, self.submitted.as_ref()?);
        if self.status() != Status::Responded(Outcome::Verdict(Verdict::Accept)) {
            return None;
        }
        Some(
            form.questions
                .iter()
                .filter_map(|question| {
                    let value = content.get(question.key())?;
                    let answer = match value {
                        Value::Array(labels) => labels
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                        value => value.as_str().unwrap_or_default().to_owned(),
                    };
                    Some((
                        question.question.clone(),
                        (!question.secret).then_some(answer),
                    ))
                })
                .collect(),
        )
    }

    /// Whether the card is answered for good: the server settled it or took
    /// the viewer's verdict, so its form never comes back.
    pub fn is_final(&self) -> bool {
        self.settled.is_some() || matches!(self.local, Some(Local::Sent(_)))
    }

    /// Takes the secret answers out of the form once they are sent or the
    /// form is gone (`AskUserQuestionForm.tsx:223-238`).
    fn forget_secrets(&mut self) {
        if let Some(form) = &mut self.form {
            form.forget_secrets();
        }
    }

    pub fn status(&self) -> Status {
        let local = match self.local {
            Some(Local::Sending(verdict) | Local::Sent(verdict)) => Some(verdict),
            None => None,
        };
        let outcome = match (self.settled, local) {
            (Some(Settled::Verdict(verdict)), _) => Outcome::Verdict(verdict),
            (Some(Settled::Cancelled), _) => Outcome::Cancelled,
            (Some(Settled::Unanswered), _) => Outcome::Expired,
            (Some(Settled::Unknown) | None, Some(verdict)) => Outcome::Verdict(verdict),
            (Some(Settled::Unknown), None) => Outcome::Elsewhere,
            (None, None) => return Status::Pending,
        };
        Status::Responded(outcome)
    }

    /// What the title's `· …` names: the policy that asked, or for a native
    /// bridge's synthetic policy the product that asked, or nothing
    /// (`ApprovalCard.tsx:534-541`).
    pub fn policy_label(&self) -> Option<&str> {
        let policy = self.request.policy_name.as_str();
        let label = if is_native_policy(policy) {
            native_product(policy).unwrap_or_default()
        } else {
            policy
        };
        (!label.is_empty()).then_some(label)
    }

    /// The hook phase the pending title shows in parentheses; native
    /// prompts hide theirs (`ApprovalCard.tsx:542-545`).
    pub fn phase(&self) -> Option<&str> {
        let phase = self.request.phase.as_str();
        (!phase.is_empty() && !is_native_policy(&self.request.policy_name)).then_some(phase)
    }

    /// The gated value, pretty-printed as the official card does
    /// (`formatPreview`, `lib/previewFormat.ts:95-116`), or nothing.
    pub fn preview(&self) -> Option<String> {
        let preview = format_preview(&self.request.content_preview);
        (!preview.is_empty()).then_some(preview)
    }

    /// The message split around the tool name a harness bridge sets in
    /// bold (`"<x> wants to call **Tool**"`), the only shape the official
    /// card formats (`ElicitationMessage.tsx`).
    pub fn message_parts(&self) -> (&str, Option<&str>) {
        let message = self.message();
        let tool = message
            .strip_suffix("**")
            .and_then(|rest| rest.rsplit_once("**"))
            .filter(|(lead, tool)| {
                !tool.is_empty()
                    && !tool.contains(|c: char| c.is_whitespace() || c == '*')
                    && [" wants to call ", " wants to use "]
                        .iter()
                        .any(|verb| lead.len() > verb.len() && lead.ends_with(verb))
            });
        match tool {
            Some((lead, tool)) => (lead, Some(tool)),
            None => (message, None),
        }
    }
}

/// The session's approvals, in the order they arrived.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Approvals(Vec<Approval>);

impl Approvals {
    /// Takes a request shown in the session `session_id` that arrived after
    /// `at` transcript items, standing alone or in its turn (`own`), and
    /// says whether a card was added. Only a binary approval or a question
    /// prompt makes one, the session's own or one a sub-agent's mirrored
    /// into it, which names that sub-agent (`target_session_id`,
    /// `ApprovalCard.tsx:1145-1187`). A request for an approval already
    /// known changes nothing.
    pub fn request(
        &mut self,
        request: ElicitationRequest,
        session_id: &str,
        at: usize,
        own: bool,
    ) -> bool {
        let requester = request
            .target_session_id
            .clone()
            .filter(|target| target != session_id);
        let form = request.questions.clone().and_then(Form::new).map(Box::new);
        if !(request.binary || form.is_some()) || self.find(&request.id).is_some() {
            return false;
        }
        self.0.push(Approval {
            request,
            at,
            own,
            local: None,
            settled: None,
            form,
            submitted: None,
            requester,
            requester_label: None,
        });
        true
    }

    /// Names the sub-agent that asked each mirrored card by `label`.
    /// Whether `label` would name any mirrored card otherwise than now.
    pub fn renames(&self, label: impl Fn(&str) -> Option<String>) -> bool {
        self.0.iter().any(|approval| {
            approval
                .requester
                .as_deref()
                .is_some_and(|requester| label(requester) != approval.requester_label)
        })
    }

    pub fn name_requesters(&mut self, label: impl Fn(&str) -> Option<String>) -> bool {
        let mut changed = false;
        for approval in &mut self.0 {
            if let Some(requester) = &approval.requester {
                let named = label(requester);
                if named != approval.requester_label {
                    approval.requester_label = named;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Whether any card was mirrored from a sub-agent.
    pub fn any_requester(&self) -> bool {
        self.0.iter().any(|approval| approval.requester.is_some())
    }

    /// The transcript item at `index` was taken out: the cards after it
    /// keep their place among the items that stay.
    pub fn item_removed(&mut self, index: usize) {
        for approval in &mut self.0 {
            if approval.at > index {
                approval.at -= 1;
            }
        }
    }

    /// The transcript's items were put in a new order: each card's place
    /// becomes `place` of its old one.
    pub fn items_moved(&mut self, place: impl Fn(usize) -> usize) {
        for approval in &mut self.0 {
            approval.at = place(approval.at);
        }
    }

    /// Takes over the cards of `old`, the approvals of the same session
    /// before its snapshot was read again, each placed by `place` from its
    /// old position. The viewer's verdicts and the server's settlements
    /// stay, so a card whose verdict is on its way does not reopen. A card
    /// still pending there that the snapshot no longer lists was settled
    /// elsewhere (`reconcilePendingElicitations`, `chatStore.ts:5416-5460`).
    pub fn keep(&mut self, old: &Approvals, place: impl Fn(usize) -> usize) {
        for kept in &old.0 {
            let at = place(kept.at);
            match self.find_mut(kept.id()) {
                Some(approval) => {
                    approval.at = at;
                    approval.own = kept.own;
                    approval.local = kept.local;
                    approval.settled = kept.settled;
                    approval.form.clone_from(&kept.form);
                    approval.submitted.clone_from(&kept.submitted);
                    approval.requester_label.clone_from(&kept.requester_label);
                }
                None => {
                    let mut approval = kept.clone();
                    approval.at = at;
                    if approval.status() == Status::Pending {
                        approval.settled = Some(Settled::Unknown);
                    }
                    self.0.push(approval);
                }
            }
        }
    }

    /// Places each card that `old`, the approvals before the snapshot was
    /// read again, did not have by `place`, from where it arrived.
    pub fn place_new(&mut self, old: &Approvals, place: impl Fn(usize) -> usize) {
        for approval in &mut self.0 {
            if old.find(approval.id()).is_none() {
                approval.at = place(approval.at);
            }
        }
    }

    /// The viewer chose `verdict` on the card `id`: it shows at once.
    /// Says whether it is to be sent, which only a pending card's is.
    pub fn choose(&mut self, id: &str, verdict: Verdict) -> bool {
        match self.find_mut(id) {
            Some(approval) if approval.status() == Status::Pending => {
                approval.local = Some(Local::Sending(verdict));
                approval.forget_secrets();
                true
            }
            _ => false,
        }
    }

    /// The verdict sent for `id` was accepted or not. Refused, or never
    /// answered, the card is pending again unless the server settled it: a
    /// question form comes back at the step it was on, its answers kept but
    /// the secret ones, which start over.
    pub fn answered(&mut self, id: &str, accepted: bool) -> bool {
        let Some(approval) = self.find_mut(id) else {
            return false;
        };
        let Some(Local::Sending(verdict)) = approval.local else {
            return false;
        };
        approval.local = accepted.then_some(Local::Sent(verdict));
        approval.forget_secrets();
        if !accepted {
            approval.submitted = None;
            if let Some(form) = &mut approval.form {
                form.reopen();
            }
        }
        true
    }

    /// The pending form of the card `id`, to change.
    fn pending_form(&mut self, id: &str) -> Option<&mut Form> {
        self.find_mut(id)
            .filter(|approval| approval.status() == Status::Pending)
            .and_then(|approval| approval.form.as_deref_mut())
    }

    /// The viewer picked option `option` of the question shown on `id`:
    /// a single-select question takes it instead of any other answer, a
    /// multi-select one toggles it.
    pub fn pick(&mut self, id: &str, option: usize) -> bool {
        let Some(form) = self.pending_form(id) else {
            return false;
        };
        let step = form.step;
        let question = &form.questions[step];
        let Some(label) = question.options.get(option).map(|o| o.label.clone()) else {
            return false;
        };
        let answer = &mut form.answers[step];
        if question.multi_select {
            match answer.chosen.iter().position(|chosen| *chosen == label) {
                Some(at) => {
                    answer.chosen.remove(at);
                }
                None => answer.chosen.push(label),
            }
        } else {
            answer.chosen = vec![label];
            answer.own = false;
        }
        true
    }

    /// The viewer picked the own-answer row of the question shown on `id`:
    /// a single-select question takes it instead of its options, a
    /// multi-select one toggles it.
    pub fn pick_own(&mut self, id: &str) -> bool {
        let Some(form) = self.pending_form(id) else {
            return false;
        };
        let step = form.step;
        let multi = form.questions[step].multi_select;
        let answer = &mut form.answers[step];
        if multi {
            answer.own = !answer.own;
        } else {
            answer.own = true;
            answer.chosen.clear();
        }
        true
    }

    /// The own answer to question `index` of `id` now reads `text`. Typing
    /// picks the own-answer row; clearing it does not unpick it.
    pub fn type_own(&mut self, id: &str, index: usize, text: &str) -> bool {
        let Some(form) = self.pending_form(id) else {
            return false;
        };
        let Some(answer) = form.answers.get_mut(index) else {
            return false;
        };
        if answer.text == text {
            return false;
        }
        answer.text = text.to_owned();
        if !text.is_empty() && !answer.own {
            answer.own = true;
            if !form.questions[index].multi_select {
                answer.chosen.clear();
            }
        }
        true
    }

    /// Shows step `step` of the form on `id`.
    pub fn go(&mut self, id: &str, step: usize) -> bool {
        let Some(form) = self.pending_form(id) else {
            return false;
        };
        let moved = step != form.step && step < form.questions.len();
        form.go(step);
        moved
    }

    /// The viewer submitted the form on `id`: it shows as submitted at once.
    /// Returns the answers to send, which only a pending form with every
    /// question answered has. A secret answer goes out but is kept nowhere:
    /// the submitted list holds only that it was given.
    pub fn submit(&mut self, id: &str) -> Option<Content> {
        let approval = self
            .find_mut(id)
            .filter(|approval| approval.status() == Status::Pending)?;
        let form = approval.form.as_ref()?;
        let content = form.content()?;
        let mut shown = content.clone();
        for question in form.questions.iter().filter(|question| question.secret) {
            if let Some(value) = shown.get_mut(question.key()) {
                *value = Value::Null;
            }
        }
        approval.local = Some(Local::Sending(Verdict::Accept));
        approval.submitted = Some(shown);
        approval.forget_secrets();
        Some(content)
    }

    /// The server settled an approval, and says whether a card changed.
    /// Only its first settlement of a card counts.
    pub fn resolved(&mut self, resolution: ElicitationResolution) -> bool {
        match self.find_mut(&resolution.id) {
            Some(approval) if approval.settled.is_none() => {
                let before = approval.status();
                approval.settled = Some(resolution.settled);
                approval.forget_secrets();
                approval.status() != before
            }
            _ => false,
        }
    }

    /// Whether a card of any kind held here waits for the viewer's answer:
    /// never answered, or pending again after its verdict failed.
    pub fn has_pending(&self) -> bool {
        self.0
            .iter()
            .any(|approval| approval.status() == Status::Pending)
    }

    /// Whether one of the session's own cards waits: a card mirrored from
    /// a sub-agent leaves the composer free (`hasPendingOwnElicitation`,
    /// `ChatPage.tsx:2650-2655`).
    pub fn has_pending_own(&self) -> bool {
        self.0
            .iter()
            .any(|approval| approval.status() == Status::Pending && approval.requester.is_none())
    }

    /// The question prompt keys pressed outside any form answer: the newest
    /// one still waiting (`keyboardActiveQuestionId`,
    /// `chatBubbleParts.tsx:591-601`).
    pub fn keyboard_question(&self) -> Option<&Approval> {
        self.pending().filter(|card| card.form.is_some()).last()
    }

    /// The cards still waiting, which the transcript draws after its rows.
    pub fn pending(&self) -> impl Iterator<Item = &Approval> {
        self.0
            .iter()
            .filter(|approval| approval.status() == Status::Pending)
    }

    /// The answered cards, which go back to where they arrived, in that
    /// order.
    pub fn responded(&self) -> Vec<&Approval> {
        let mut responded: Vec<&Approval> = self
            .0
            .iter()
            .filter(|approval| approval.status() != Status::Pending)
            .collect();
        responded.sort_by_key(|approval| approval.at);
        responded
    }

    /// Every card, in the order they arrived.
    pub fn all(&self) -> impl Iterator<Item = &Approval> {
        self.0.iter()
    }

    pub fn find(&self, id: &str) -> Option<&Approval> {
        self.0.iter().find(|approval| approval.id() == id)
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut Approval> {
        self.0.iter_mut().find(|approval| approval.id() == id)
    }
}

/// The policy name a harness-native bridge stamps instead of a policy
/// anyone wrote (`isNativePolicyName`, `lib/nativeCodingAgents.ts:318-365`).
fn is_native_policy(policy: &str) -> bool {
    policy == "native_permission" || native_product(policy).is_some()
}

/// The coding agent a `<vendor>_native_` policy names, by its display name.
fn native_product(policy: &str) -> Option<&'static str> {
    const VENDORS: [(&str, &str); 13] = [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("opencode", "OpenCode"),
        ("devin", "Devin"),
        ("cursor", "Cursor"),
        ("pi", "Pi"),
        ("kiro", "Kiro"),
        ("agy", "Antigravity"),
        ("goose", "Goose"),
        ("qwen", "Qwen Code"),
        ("kimi", "Kimi"),
        ("hermes", "Hermes"),
        ("antigravity", "Antigravity"),
    ];
    VENDORS
        .iter()
        .find(|(vendor, _)| {
            policy
                .strip_prefix(vendor)
                .is_some_and(|rest| rest.starts_with("_native_"))
        })
        .map(|(_, name)| *name)
}

const INDENT: &str = "  ";

/// JSON and `ToolName({...})` previews pretty-printed with two spaces,
/// truncated ones too; anything else unchanged.
fn format_preview(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with(['{', '[']) {
        return format_jsonish(trimmed);
    }
    let name_end = trimmed.find('(').unwrap_or(0);
    let (name, body) = trimmed.split_at(name_end);
    let is_name = name.chars().enumerate().all(|(i, c)| {
        c.is_ascii_alphabetic()
            || c == '_'
            || (i > 0 && (c.is_ascii_digit() || c == '.' || c == '-'))
    });
    if name_end > 0 && is_name {
        let body = &body[1..];
        let (body, closed) = match body.strip_suffix(')') {
            Some(body) => (body, true),
            None => (body, false),
        };
        if body.starts_with(['{', '[']) {
            let close = if closed { ")" } else { "" };
            return format!("{name}({}{close}", format_jsonish(body));
        }
    }
    raw.to_owned()
}

/// Two-space indents around structural tokens, as `JSON.stringify(.., 2)`
/// writes a preview that parses and `reindentJsonish` one cut off: string
/// contents stay as they are, empty containers stay `{}` and `[]`.
fn format_jsonish(text: &str) -> String {
    let parses = serde_json::from_str::<serde_json::Value>(text).is_ok();
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;
    let skip_spaces = |i: &mut usize| {
        while chars.get(*i + 1) == Some(&' ') {
            *i += 1;
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else {
            match c {
                '"' => {
                    in_string = true;
                    out.push(c);
                }
                '{' | '[' => {
                    let closer = if c == '{' { '}' } else { ']' };
                    if chars.get(i + 1) == Some(&closer) {
                        out.push(c);
                        out.push(closer);
                        i += 1;
                    } else {
                        depth += 1;
                        out.push(c);
                        out.push('\n');
                        out.push_str(&INDENT.repeat(depth));
                        skip_spaces(&mut i);
                    }
                }
                '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    out.push('\n');
                    out.push_str(&INDENT.repeat(depth));
                    out.push(c);
                }
                ',' => {
                    out.push_str(",\n");
                    out.push_str(&INDENT.repeat(depth));
                    skip_spaces(&mut i);
                }
                ':' if parses => {
                    out.push_str(": ");
                    skip_spaces(&mut i);
                }
                ' ' | '\n' | '\t' | '\r' if parses => {}
                _ => out.push(c),
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_preview;

    #[test]
    fn approval_preview_reads_as_the_official_card_prints_it() {
        assert_eq!(
            format_preview(r#"{"command": "printf approval-resumed"}"#),
            "{\n  \"command\": \"printf approval-resumed\"\n}"
        );
        assert_eq!(
            format_preview(r#"{"a":[1, {"b": "x, y"}],"c":{}}"#),
            "{\n  \"a\": [\n    1,\n    {\n      \"b\": \"x, y\"\n    }\n  ],\n  \"c\": {}\n}"
        );
        assert_eq!(
            format_preview(r#"Bash({"command": "ls", "description": "Li"#),
            "Bash({\n  \"command\": \"ls\",\n  \"description\": \"Li"
        );
        assert_eq!(
            format_preview("Should I go on (or not)?"),
            "Should I go on (or not)?"
        );
        assert_eq!(format_preview("   "), "");
    }
}
