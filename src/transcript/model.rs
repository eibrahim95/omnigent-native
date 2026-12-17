//! A session's transcript: the items the server committed, keyed by item id
//! and, for tool calls, by call id, and the rows the official transcript
//! draws for them (`lib/itemsToBlocks.ts`, `lib/renderItems.ts`,
//! `components/blocks/BlockRenderer.tsx` at v0.24.0).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use rust_i18n::t;
use serde_json::Value;

use super::approval::{Approval, Approvals};
pub use rows::Bubbles;
use rows::{Items, Tracked};

mod rows;
use super::edit_diff;
use super::startup::Startup;
use crate::composer::model_choice::{ModelState, is_model_note};
use crate::server::elicitation::ElicitationRequest;
use crate::server::stream::SessionEvent;
use crate::server::wire::{ItemPage, SessionSnapshot, SessionStatus, SnapshotItem};

/// The label an `omni_project` session is filed under before `project_id`
/// (`shell/sidebarNav.ts`).
const PROJECT_LABEL: &str = "omni_project";
/// How many calls of a live turn's trailing run stay as rows
/// (`STREAMING_TAIL`, `BlockRenderer.tsx:51`).
const STREAMING_TAIL: usize = 3;

/// What an item holds, decoded from the snapshot's nested `data`.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A user message: the viewer's prompt, or a `[System: …]` note, and
    /// the images and files sent with it, in the order they were attached.
    User(String, Vec<Attachment>),
    Assistant(String),
    /// A tool call. `call_id` pairs it with its output, an empty one
    /// included; a call without one pairs with nothing.
    Call {
        call_id: Option<String>,
        name: String,
        arguments: Arc<Value>,
    },
    /// A call's output, as the tool wrote it. Shared, since the rows are
    /// drawn from it on every frame.
    Output {
        call_id: Option<String>,
        output: Arc<str>,
    },
    /// A failure the server recorded in the transcript (`error` items,
    /// `lib/blocks.ts` `ErrorBlock`).
    Error(Failure),
    /// An item the transcript does not draw, such as a terminal
    /// `resource_event`.
    Other,
}

/// An `error` item's fields, as the server wrote them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failure {
    pub message: String,
    pub source: String,
    pub code: String,
    /// `info` draws a neutral notice instead of a failure.
    pub info: bool,
    pub title: Option<String>,
    pub cause: Option<String>,
    pub remediation: Option<String>,
}

/// An image or file sent with a user message, as its content block names
/// it (`input_image` or `input_file`).
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub image: bool,
    /// The stored file's id, when the block names one.
    pub file_id: Option<String>,
    /// An image sent inline, as a `data:image/…` URL.
    pub inline: Option<String>,
    pub filename: Option<String>,
}

impl Attachment {
    /// The attachments of a message's content, in order.
    pub fn all_in(content: &Value) -> Vec<Self> {
        let Value::Array(blocks) = content else {
            return Vec::new();
        };
        let text = |block: &Value, key: &str| {
            block[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        blocks
            .iter()
            .filter_map(|block| {
                let image = match block["type"].as_str()? {
                    "input_image" => true,
                    "input_file" => false,
                    _ => return None,
                };
                Some(Self {
                    image,
                    file_id: text(block, "file_id"),
                    inline: image
                        .then(|| text(block, "image_url"))
                        .flatten()
                        .filter(|url| {
                            url.get(..11)
                                .is_some_and(|head| head.eq_ignore_ascii_case("data:image/"))
                        }),
                    filename: text(block, "filename"),
                })
            })
            .collect()
    }

    /// What the attachment is called: its file name, else its id
    /// (`attachmentLabel`, `lib/blocks.ts:156-158`).
    pub fn name(&self) -> Option<&str> {
        self.filename.as_deref().or(self.file_id.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub response_id: Option<String>,
    /// Unix seconds, as the server stamped it.
    pub created_at: Option<f64>,
    /// When the stream showed it, on [`Moment::clock`].
    pub seen: Option<Seen>,
    pub content: Content,
}

/// When an item seen live first and last changed, on [`Moment::clock`]: a
/// message grown from deltas starts at its first delta and ends when it is
/// finished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub first: f64,
    pub last: f64,
}

impl Seen {
    fn at(clock: f64) -> Self {
        Self {
            first: clock,
            last: clock,
        }
    }
}

impl Item {
    pub fn from_snapshot(item: &SnapshotItem) -> Self {
        let data = &item.data;
        let text = |part: &str| -> String {
            match &data["content"] {
                Value::String(text) => text.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter(|p| p["type"] == part)
                    .filter_map(|p| p["text"].as_str())
                    .collect(),
                _ => String::new(),
            }
        };
        let string = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        // An empty call id is an id, as the official reader keeps it
        // (`String(rec.call_id ?? "")`, `lib/sse.ts:1281,1291`); only a
        // missing one pairs with nothing.
        let call_id = || data["call_id"].as_str().map(str::to_owned);
        let content = match (item.kind.as_str(), data["role"].as_str()) {
            ("message", Some("user")) => {
                Content::User(text("input_text"), Attachment::all_in(&data["content"]))
            }
            ("message", Some("assistant")) => Content::Assistant(text("output_text")),
            ("function_call", _) => Content::Call {
                call_id: call_id(),
                name: string("name"),
                arguments: Arc::new(match &data["arguments"] {
                    Value::String(raw) => {
                        serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone()))
                    }
                    other => other.clone(),
                }),
            },
            ("function_call_output", _) => Content::Output {
                call_id: call_id(),
                output: match &data["output"] {
                    Value::String(output) => output.as_str().into(),
                    Value::Null => "".into(),
                    other => other.to_string().into(),
                },
            },
            ("error", _) => {
                let optional = |key: &str| {
                    data[key]
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                };
                Content::Error(Failure {
                    message: string("message"),
                    source: string("source"),
                    code: string("code"),
                    info: data["level"] == "info",
                    title: optional("title"),
                    cause: optional("cause"),
                    remediation: optional("remediation"),
                })
            }
            _ => Content::Other,
        };
        Self {
            id: item.id.clone(),
            response_id: item.response_id.clone(),
            created_at: item.created_at,
            seen: None,
            content,
        }
    }

    /// A committed item as the stream sends it: flat, its type-specific
    /// fields beside its id (`response.output_item.done`).
    pub fn from_live(item: &Value) -> Option<Self> {
        let flat = SnapshotItem {
            id: item["id"].as_str()?.to_owned(),
            kind: item["type"].as_str()?.to_owned(),
            status: item["status"].as_str().map(str::to_owned),
            response_id: item["response_id"].as_str().map(str::to_owned),
            created_at: item["created_at"].as_f64(),
            data: item.clone(),
        };
        Some(Self::from_snapshot(&flat))
    }

    fn call_id(&self) -> Option<&str> {
        match &self.content {
            Content::Call { call_id, .. } => call_id.as_deref(),
            _ => None,
        }
    }

    fn output_of(&self) -> Option<&str> {
        match &self.content {
            Content::Output { call_id, .. } => call_id.as_deref(),
            _ => None,
        }
    }

    /// What a call is known by: its call id, or its item id when it has
    /// none.
    fn call_key(&self) -> &str {
        self.call_id().unwrap_or(&self.id)
    }

    /// Whether `other` is this item seen again: the same id, or for a call
    /// or its output the same call id, since those change their item id
    /// between live events and the snapshot (spec #10 notes, wire.md 3.5).
    /// Whether this item stands where `other` stood before the snapshot
    /// was read again: the same item, or the message a streamed text row
    /// became.
    fn continues(&self, other: &Item) -> bool {
        self.repeats(other)
            || (matches!(other.content, Content::Assistant(_))
                && self.content == other.content
                && self.response_id == other.response_id)
    }

    fn repeats(&self, other: &Item) -> bool {
        self.id == other.id
            || other
                .call_id()
                .is_some_and(|call| self.call_id() == Some(call))
            || other
                .output_of()
                .is_some_and(|call| self.output_of() == Some(call))
    }
}

/// What tells `item` apart from every other item of its session: its id,
/// and for a call or a call's output its call id, since a call's item id
/// differs between its live events and the server's record (spec #10
/// notes, wire.md 3.5).
fn identity(item: &Item) -> Vec<(u8, String)> {
    let mut keys = vec![(0, item.id.clone())];
    keys.extend(item.call_id().map(|call| (1, call.to_owned())));
    keys.extend(item.output_of().map(|call| (2, call.to_owned())));
    keys
}

/// When something happened, in seconds on the page's steady clock. It is
/// never compared with the server's stamps (`turnWorkedForS`,
/// `renderItems.ts:1487-1517`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    pub clock: f64,
}

/// The text row the stream is growing: its delta key (`message_id` and
/// `index`, null for in-process harnesses) and the row's id.
#[derive(Clone, Debug, PartialEq)]
struct OpenText {
    response: Option<String>,
    message: Option<String>,
    index: Option<u64>,
    id: String,
}

/// When a call seen live started and, once its output came, ended.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CallTime {
    start: f64,
    end: Option<f64>,
}

/// One session's transcript as loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub session_id: String,
    pub title: Option<String>,
    pub status: Option<SessionStatus>,
    /// Whether the session is filed in a project folder.
    pub filed: bool,
    /// The agent's name, which a turn's failure names.
    agent_name: Option<String>,
    /// The working directory, worktree branch, model and host the snapshot
    /// names, which the composer shows.
    pub workspace: Option<String>,
    pub git_branch: Option<String>,
    pub model: ModelState,
    pub host_id: Option<String>,
    pub host_online: Option<bool>,
    pub runner_online: Option<bool>,
    /// Unix seconds.
    pub updated_at: i64,
    pub project_id: Option<String>,
    pub labels: HashMap<String, String>,
    /// The viewer's access level (read 1, edit 2, manage 3, owner 4).
    pub permission_level: Option<u8>,
    /// The session that delegated to this one, for a sub-agent.
    pub parent_session_id: Option<String>,
    /// A sub-agent's name as its parent gave it.
    pub sub_agent_name: Option<String>,
    items: Items,
    /// The response the stream reports on now.
    response: Option<String>,
    open_text: Option<OpenText>,
    /// Rows grown from deltas that no finished item has named yet.
    streamed: Vec<String>,
    calls: HashMap<String, CallTime>,
    /// What the calls whose time changed since the rows were last read
    /// are known by.
    calls_touched: Vec<String>,
    rows_grown: usize,
    /// Whether the session's stream still reports on it.
    followed: bool,
    /// Whether the stream was lost, which fails the turn it was following
    /// (`failUnavailableStream`, `chatStore.ts:10925-10955`).
    failed: bool,
    /// The responses the server stopped (`response.cancelled` or
    /// `response.incomplete`), which never run again.
    stopped: Vec<String>,
    /// The responses that finished (`response.completed` or
    /// `response.failed`) or that a newer response took over from.
    ended: Vec<String>,
    /// The turn the stream reported on was stopped: the session no longer
    /// works on it, whatever its status still says, until the server
    /// starts working again.
    settled: bool,
    /// The response the server was asked to interrupt
    /// (`session.interrupted`), which reads interrupted once it stops.
    interrupting: Option<String>,
    /// The responses that ended interrupted. The newest keeps its marker
    /// while the stream reports on no newer one, as the official marker
    /// follows the active response (`renderItems.ts:1114-1119`).
    interrupted: Vec<String>,
    approvals: Tracked<Approvals>,
    /// Whether the stream has named a response, which a tool call's
    /// approval then belongs to (`state.responseId`, `blockStream.ts`).
    turn_under_way: bool,
    counts: EditCounts,
    /// The cursor of the next older page of items, while there is one.
    older: Option<String>,
    /// What the session waits for in the agent's terminal, which no chat
    /// card can answer (`blockedOn`, `chatStore.ts:9929-9934`).
    blocked_on: Option<String>,
    /// Whether the stream has reported a status since the session was
    /// opened: from then on it, not the session's list row, says whether
    /// the session waits in its terminal.
    status_streamed: bool,
    /// What the session's list row last said it waits for, and what it
    /// said when the stream last reported a status: the row speaks again
    /// only once it says something else.
    listed: Option<String>,
    listed_at_status: Option<String>,
    /// The session's managed sandbox launch, if it had one.
    pub startup: Startup,
}

/// Why the viewer may only read a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// The viewer has read access only.
    Viewer,
    /// A sub-agent session that was closed.
    Closed,
    /// A Claude Code sub-agent, which nobody writes to.
    SubAgent,
}

impl Transcript {
    pub fn from_snapshot(mut snapshot: SessionSnapshot) -> Self {
        let items: Vec<Item> = std::mem::take(&mut snapshot.items)
            .iter()
            .map(Item::from_snapshot)
            .collect();
        Self::from_parts(snapshot, items)
    }

    /// The session as the official chat opens it: its slim snapshot and
    /// the newest page of its items, which the server sends newest first
    /// and the transcript shows oldest first, each item once by its id
    /// (`fetchSessionItemsPage`, `sessionsApi.ts:1719-1737`). The
    /// snapshot's own items, if a server sent any, are not read, as the
    /// official chat never reads them (`routes_core.py:2590-2595`).
    pub fn opened(mut snapshot: SessionSnapshot, page: &ItemPage) -> Self {
        snapshot.items.clear();
        let items: Vec<Item> = page.data.iter().rev().filter_map(Item::from_live).collect();
        let mut transcript = Self::from_parts(snapshot, items);
        transcript.older = page.has_more.then(|| page.last_id.clone()).flatten();
        transcript
    }

    /// The cursor of the page of items older than those read, while the
    /// server has more (the page's `last_id` while `has_more`).
    pub fn older_page(&self) -> Option<&str> {
        self.older.as_deref()
    }

    /// Puts `page`, the page of items older than those read (newest
    /// first, as the server sends it), before them, oldest first. An item
    /// the transcript holds already is not added again, as the official
    /// prepend drops a loaded item (`loadMoreHistory`,
    /// `chatStore.ts:4544-4549`), but it moves to its place in the page:
    /// the stream may have shown it after the newest items, and the
    /// server's page says it is older. It then reads as the server records
    /// it, as an opened item does ([`Self::merge`]). The approval cards stay
    /// after the item they followed that did not move. The cursor moves to
    /// the page's `last_id` while the server has more; an empty page ends
    /// the history too, so the same cursor is never asked for twice. Says
    /// how many items came that the transcript did not hold.
    pub fn prepend_older(&mut self, page: &ItemPage) -> usize {
        let mut held: HashMap<(u8, String), usize> = HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            for key in identity(item) {
                held.entry(key).or_insert(index);
            }
        }
        let mut seen: HashSet<(u8, String)> = HashSet::new();
        let mut moved = vec![false; self.items.len()];
        let mut older: Vec<Item> = Vec::new();
        let mut count = 0;
        for mut item in page.data.iter().rev().filter_map(Item::from_live) {
            let keys = identity(&item);
            if keys.iter().any(|key| seen.contains(key)) {
                continue;
            }
            let index = keys
                .iter()
                .filter_map(|key| held.get(key))
                .copied()
                .find(|index| !moved[*index]);
            seen.extend(keys);
            match index {
                Some(index) => {
                    let known = &self.items[index];
                    item.response_id = item.response_id.or_else(|| known.response_id.clone());
                    item.created_at = item.created_at.or(known.created_at);
                    item.seen = item.seen.or(known.seen);
                    moved[index] = true;
                    older.push(item);
                }
                None => {
                    count += 1;
                    older.push(item);
                }
            }
        }
        let front = older.len();
        let mut place = vec![0; self.items.len()];
        for (kept, (index, _)) in moved
            .iter()
            .enumerate()
            .filter(|(_, moved)| !**moved)
            .enumerate()
        {
            place[index] = front + kept;
        }
        let items = self.items.take();
        older.extend(
            items
                .into_iter()
                .zip(&moved)
                .filter(|(_, moved)| !**moved)
                .map(|(item, _)| item),
        );
        self.items.replace(older);
        self.approvals.items_moved(|at| {
            (0..at)
                .rev()
                .find(|index| !moved[*index])
                .map_or(front, |index| place[index] + 1)
        });
        self.older = page
            .has_more
            .then(|| page.last_id.clone())
            .flatten()
            .filter(|_| !page.data.is_empty());
        count
    }

    fn from_parts(snapshot: SessionSnapshot, items: Vec<Item>) -> Self {
        let filed = snapshot.project_id.is_some() || snapshot.labels.contains_key(PROJECT_LABEL);
        let model = ModelState::from_snapshot(&snapshot);
        let startup = Startup::from_snapshot(&snapshot);
        let mut transcript = Self {
            session_id: snapshot.id,
            title: snapshot.title,
            status: snapshot.status,
            filed,
            agent_name: snapshot.agent_name,
            workspace: snapshot.workspace,
            git_branch: snapshot.git_branch,
            model,
            host_id: snapshot.host_id,
            host_online: snapshot.host_online,
            runner_online: snapshot.runner_online,
            updated_at: snapshot.updated_at,
            project_id: snapshot.project_id,
            labels: snapshot.labels,
            permission_level: snapshot.permission_level,
            parent_session_id: snapshot.parent_session_id.filter(|id| !id.is_empty()),
            sub_agent_name: snapshot.sub_agent_name,
            items: Items::default(),
            response: snapshot.active_response_id,
            open_text: None,
            streamed: Vec::new(),
            calls: HashMap::new(),
            calls_touched: Vec::new(),
            rows_grown: 0,
            followed: true,
            failed: false,
            stopped: Vec::new(),
            ended: Vec::new(),
            settled: false,
            interrupting: None,
            interrupted: Vec::new(),
            approvals: Tracked::default(),
            turn_under_way: false,
            counts: EditCounts::default(),
            older: None,
            blocked_on: None,
            status_streamed: false,
            listed: None,
            listed_at_status: None,
            startup,
        };
        transcript.merge(items);
        for request in snapshot
            .pending_elicitations
            .iter()
            .filter_map(ElicitationRequest::from_event)
        {
            let at = transcript.items.len();
            transcript
                .approvals
                .request(request, &transcript.session_id, at, true);
        }
        transcript
    }

    /// The agent's name, as the snapshot gives it.
    pub fn agent_name(&self) -> Option<&str> {
        self.agent_name.as_deref()
    }

    /// A sub-agent's name for the composer's "Chatting with sub-agent"
    /// tray: the title's tail after its agent type, else the title, else
    /// the names the server gave it (`subAgentComposerLabel`,
    /// `shell/subagentLabel.ts:67-92`).
    pub fn sub_agent_label(&self) -> String {
        sub_agent_label(
            self.title.as_deref(),
            self.sub_agent_name.as_deref(),
            self.agent_name.as_deref(),
        )
    }

    /// The session's approval cards.
    pub fn approvals(&self) -> &Approvals {
        &self.approvals
    }

    /// The session's approval cards, to change.
    pub fn approvals_mut(&mut self) -> &mut Approvals {
        &mut self.approvals
    }

    /// Takes over the approval cards of `old`, this session's transcript
    /// before its snapshot was read again, each after the item it followed
    /// there (the last one this transcript still holds).
    pub fn keep_approvals(&mut self, old: &Transcript) {
        let items = &self.items;
        let place = |at: usize| {
            old.items[..at.min(old.items.len())]
                .iter()
                .rev()
                .find_map(|before| items.iter().position(|item| item.continues(before)))
                .map_or(0, |index| index + 1)
        };
        let mut approvals = std::mem::take(&mut self.approvals);
        approvals.keep(&old.approvals, place);
        self.approvals = approvals;
    }

    /// This transcript caught up with `fresh`, the session's snapshot read
    /// again (`reconcileOnReconnect`, `chatStore.ts:7059-7270`). The rows
    /// stay, each committed item the snapshot holds takes its saved form
    /// in its place, and the items it holds that are not shown come in
    /// after the shown item before them, matched by item id (a call and its
    /// output also by call id). Text grown from deltas that no finished
    /// item named is dropped: the stream that grew it is gone, and the new
    /// one sends the turn's text so far again. When the snapshot shares no
    /// item with the rows, the gap is too long to bridge, and its items take
    /// the place of the rows (`rehydrateWindowOnReconnect`), and the older
    /// pages read go with them. Otherwise the older pages read stay above
    /// the newest page `fresh` holds, and so does their cursor, so the next
    /// older page is the one after them (M12-1). An approval
    /// card only `fresh` has goes after the item it followed there. The
    /// session's own state comes from `fresh`, and what this page saw of
    /// its turns stays where `fresh` does not tell otherwise.
    pub fn caught_up(&self, mut fresh: Transcript) -> Transcript {
        let mut items: Vec<Item> = self
            .items
            .iter()
            .filter(|item| !self.streamed.contains(&item.id))
            .cloned()
            .collect();
        let first_shown = fresh
            .items
            .iter()
            .find_map(|item| items.iter().position(|known| known.repeats(item)));
        if let Some(mut at) = first_shown {
            let read: Vec<Item> = fresh.items.to_vec();
            for mut item in fresh.items.take() {
                match items.iter().position(|known| known.repeats(&item)) {
                    Some(index) => {
                        let known = &items[index];
                        item.response_id = item.response_id.or_else(|| known.response_id.clone());
                        item.created_at = item.created_at.or(known.created_at);
                        item.seen = item.seen.or(known.seen);
                        items[index] = item;
                        at = index + 1;
                    }
                    None => {
                        items.insert(at, item);
                        at += 1;
                    }
                }
            }
            let place = |at: usize| {
                read[..at.min(read.len())]
                    .iter()
                    .rev()
                    .find_map(|before| items.iter().position(|item| item.repeats(before)))
                    .map_or(0, |index| index + 1)
            };
            fresh.approvals.place_new(&self.approvals, place);
            fresh.items.replace(items);
            fresh.older = self.older.clone();
        }
        fresh.calls = self.calls.clone();
        fresh.rows_grown = self.rows_grown;
        fresh.keep_approvals(self);
        fresh.keep_terminal_wait(self);
        fresh.keep_turns(self);
        fresh
    }

    /// Takes over what `old`, this session's transcript before its snapshot
    /// was read again, saw of its turns, which a snapshot does not hold:
    /// the responses that ended, stopped or ended interrupted, and whether
    /// the current one was stopped or asked to stop. A snapshot that names
    /// a newer response than `old` did starts that one afresh; one that
    /// names none keeps `old`'s, ended unless the session still works.
    fn keep_turns(&mut self, old: &Transcript) {
        self.stopped = old.stopped.clone();
        self.ended = old.ended.clone();
        self.interrupted = old.interrupted.clone();
        let named = self.response.is_some();
        if !named || self.response == old.response {
            self.response = old.response.clone();
            self.settled = old.settled;
            self.interrupting = old.interrupting.clone();
        } else if let Some(previous) = &old.response
            && !self.is_older(previous)
        {
            self.ended.push(previous.clone());
        }
        if self
            .response
            .as_ref()
            .is_some_and(|id| self.stopped.contains(id))
        {
            self.settled = true;
        }
        if !self.is_working() {
            self.settle_interrupt();
            if !named
                && let Some(id) = self.response.clone()
                && !self.is_older(&id)
            {
                self.ended.push(id);
            }
        }
    }

    /// Drops the text grown from deltas that no finished item named, which
    /// a lost stream left unfinished (`dropEphemeralInFlightBlocks`,
    /// `chatStore.ts:6309-6343`).
    pub fn drop_partials(&mut self) {
        for id in std::mem::take(&mut self.streamed) {
            if let Some(row) = self.items.iter().position(|item| item.id == id) {
                self.items.remove(row);
                self.approvals.item_removed(row);
            }
        }
        self.open_text = None;
    }

    /// Whether any of the session's own requests waits for the viewer's
    /// answer, whatever its kind: the waiting signal, which stands in for
    /// the running indicator whatever the status reads
    /// (`computeShowsWorking`, `ChatPage.tsx:5259-5268`).
    pub fn awaits_input(&self) -> bool {
        self.approvals.has_pending_own()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Adds `item`, or puts it in the place of the item it repeats: the one
    /// with its id, or the call with its call id, since a call's item id
    /// differs between its live events and the snapshot (spec #10 notes,
    /// wire.md 3.5).
    pub fn upsert(&mut self, mut item: Item) {
        match self.items.place_of(&item) {
            Some(index) => {
                let known = &self.items[index];
                item.response_id = item.response_id.or_else(|| known.response_id.clone());
                item.created_at = item.created_at.or(known.created_at);
                item.seen = item.seen.or(known.seen);
                self.items.set(index, item);
            }
            None => self.items.push(item),
        }
    }

    /// Adds `items` in order, each once, as [`Self::upsert`] adds one, in
    /// one pass however many there are.
    fn merge(&mut self, items: Vec<Item>) {
        let mut known: HashMap<(u8, String), usize> = HashMap::new();
        let keys = identity;
        for (index, item) in self.items.iter().enumerate() {
            for key in keys(item) {
                known.entry(key).or_insert(index);
            }
        }
        for mut item in items {
            let index = keys(&item)
                .iter()
                .filter_map(|key| known.get(key))
                .min()
                .copied();
            match index {
                Some(index) => {
                    let old = &self.items[index];
                    item.response_id = item.response_id.or_else(|| old.response_id.clone());
                    item.created_at = item.created_at.or(old.created_at);
                    item.seen = item.seen.or(old.seen);
                    let now = keys(&item);
                    for key in keys(old) {
                        if !now.contains(&key) && known.get(&key) == Some(&index) {
                            known.remove(&key);
                        }
                    }
                    for key in now {
                        known.entry(key).or_insert(index);
                    }
                    self.items.set(index, item);
                }
                None => {
                    for key in keys(&item) {
                        known.entry(key).or_insert(self.items.len());
                    }
                    self.items.push(item);
                }
            }
        }
    }

    /// Takes one event of the session's stream, at `at`, and says whether
    /// the rows may have changed. A delta grows the open text row of the
    /// current response; the finished message takes that same row
    /// (`blockStream.ts:723-786`); a call shows at once and keeps its row
    /// through its later events (`blockStream.ts:518-645`); an item the
    /// transcript holds already keeps its place.
    pub fn apply(&mut self, event: SessionEvent, at: Moment) -> bool {
        match event {
            SessionEvent::Status {
                status,
                response_id,
                blocked_on,
            } => {
                let working = matches!(status, SessionStatus::Running | SessionStatus::Waiting);
                let late = response_id.as_ref().is_some_and(|id| {
                    if working {
                        self.stopped.contains(id)
                    } else {
                        !self.is_current(id) && self.is_older(id)
                    }
                });
                if late {
                    return false;
                }
                if working {
                    self.settled = false;
                    if let Some(id) = response_id {
                        self.start(id);
                    }
                } else {
                    self.settle_interrupt();
                }
                self.status = Some(status);
                self.blocked_on = blocked_on;
                self.status_streamed = true;
                self.listed_at_status.clone_from(&self.listed);
                if !self.is_working() {
                    self.open_text = None;
                }
                true
            }
            SessionEvent::ResponseStarted(id) => {
                if !self.stopped.contains(&id) {
                    self.turn_under_way = true;
                    self.start(id);
                }
                false
            }
            SessionEvent::ResponseEnded(id) => {
                if self.is_current(&id) {
                    self.open_text = None;
                    self.interrupting = None;
                }
                if !self.ended.contains(&id) {
                    self.ended.push(id);
                }
                false
            }
            SessionEvent::ResponseStopped { id, cancelled } => {
                if !self.is_current(&id) || self.stopped.contains(&id) {
                    return false;
                }
                self.open_text = None;
                self.response = Some(id.clone());
                if cancelled {
                    self.interrupting = Some(id.clone());
                }
                self.stopped.push(id);
                self.settled = true;
                self.settle_interrupt();
                true
            }
            SessionEvent::Interrupted => {
                let running = self.response.as_ref().is_some_and(|id| !self.is_older(id));
                if self.is_working() && running {
                    self.interrupting = self.response.clone();
                }
                false
            }
            SessionEvent::TextDelta {
                delta,
                message_id,
                index,
            } => {
                self.grow(&delta, message_id, index, at);
                true
            }
            SessionEvent::ItemDone(item) => match Item::from_live(&item) {
                Some(item) => {
                    if item.response_id.is_some() && !matches!(item.content, Content::User(..)) {
                        self.turn_under_way = true;
                    }
                    self.finish(item, at)
                }
                None => false,
            },
            SessionEvent::Model(model) => self.model.confirmed(model),
            SessionEvent::ModelOptions => {
                self.model.stale = true;
                false
            }
            SessionEvent::InputConsumed {
                item_id,
                kind,
                data,
            } => {
                if is_model_note(&data) {
                    self.model.stale = true;
                }
                if kind != "message" || data["is_meta"] == true || data["role"] != "user" {
                    return false;
                }
                let consumed = SnapshotItem {
                    id: item_id.clone(),
                    kind,
                    response_id: Some(item_id),
                    data,
                    ..Default::default()
                };
                self.open_text = None;
                let mut item = Item::from_snapshot(&consumed);
                item.seen = Some(Seen::at(at.clock));
                self.upsert(item);
                self.startup.consumed();
                true
            }
            SessionEvent::SandboxStatus(status) => self.startup.reached(status),
            SessionEvent::ElicitationRequest(request) => {
                let own = request.phase == "request" || !self.turn_under_way;
                self.approvals
                    .request(request, &self.session_id, self.items.len(), own)
            }
            SessionEvent::ElicitationResolved(resolution) => self.approvals.resolved(resolution),
            SessionEvent::ChildCreated { .. }
            | SessionEvent::ChangedFiles { .. }
            | SessionEvent::ChildUpdated { .. }
            | SessionEvent::Done
            | SessionEvent::Other => false,
        }
    }

    /// Whether `id` is the response the stream reports on now, or the
    /// first it names.
    fn is_current(&self, id: &str) -> bool {
        self.response.as_deref().is_none_or(|current| current == id)
    }

    /// The response the session works on now, if one is under way: the one
    /// the stream or the snapshot last named, unless it ended or stopped
    /// (`activeResponse`, `chatStore.ts:10930`).
    pub fn active_response(&self) -> Option<&str> {
        self.response.as_deref().filter(|id| !self.is_older(id))
    }

    /// Whether `id` is a response that ended, was stopped or was taken
    /// over by a newer one.
    fn is_older(&self, id: &str) -> bool {
        self.ended
            .iter()
            .chain(&self.stopped)
            .any(|known| known == id)
    }

    fn start(&mut self, id: String) {
        if self.response.as_deref() != Some(id.as_str()) {
            self.open_text = None;
            self.interrupting = None;
            self.settled = false;
            if let Some(previous) = self.response.replace(id)
                && !self.is_older(&previous)
            {
                self.ended.push(previous);
            }
        }
    }

    /// The interrupted response ended: it keeps its marker.
    fn settle_interrupt(&mut self) {
        if let Some(id) = self.interrupting.take()
            && !self.interrupted.contains(&id)
        {
            self.interrupted.push(id);
        }
    }

    fn grow(&mut self, delta: &str, message: Option<String>, index: Option<u64>, at: Moment) {
        let open = self.open_text.as_ref().filter(|open| {
            open.response == self.response && open.message == message && open.index == index
        });
        let open = open.map(|open| open.id.clone());
        let row = open.and_then(|open| self.items.place_of_id(&open));
        match row {
            Some(row) => self.items.edit(row, |item| {
                if let Content::Assistant(text) = &mut item.content {
                    text.push_str(delta);
                }
                if let Some(seen) = &mut item.seen {
                    seen.last = at.clock;
                }
            }),
            None => {
                self.rows_grown += 1;
                let id = format!("live-text-{}", self.rows_grown);
                self.items.push(Item {
                    id: id.clone(),
                    response_id: Some(self.response.clone().unwrap_or_default()),
                    created_at: None,
                    seen: Some(Seen::at(at.clock)),
                    content: Content::Assistant(delta.to_owned()),
                });
                self.streamed.push(id.clone());
                self.open_text = Some(OpenText {
                    response: self.response.clone(),
                    message,
                    index,
                    id,
                });
            }
        }
    }

    /// A reply whose stream was cut by a message sent mid-reply grows in
    /// pieces, one row before the message and one after. When the pieces of
    /// `response`, read in order and ending with `grown`, make up the
    /// finished `text`, the later pieces go and the first one is returned,
    /// to take the finished reply where it began.
    fn join_fragments(&mut self, grown: String, response: &Option<String>, text: &str) -> String {
        let pieces: Vec<String> = self
            .streamed
            .iter()
            .take_while(|id| **id != grown)
            .chain(std::iter::once(&grown))
            .filter(|id| {
                self.items.place_of_id(id).is_some_and(|at| {
                    let known = &self.items[at];
                    known.response_id == *response && matches!(known.content, Content::Assistant(_))
                })
            })
            .cloned()
            .collect();
        let mut joined = String::new();
        let mut first = None;
        for (at, id) in pieces.iter().enumerate().rev() {
            let Some(row) = self.items.place_of_id(id) else {
                break;
            };
            let Content::Assistant(piece) = &self.items[row].content else {
                break;
            };
            joined.insert_str(0, piece);
            if joined == text {
                first = Some(at);
                break;
            }
            if !text.ends_with(joined.as_str()) {
                break;
            }
        }
        let Some(first) = first.filter(|first| *first + 1 < pieces.len()) else {
            return grown;
        };
        for id in &pieces[first + 1..] {
            if let Some(row) = self.items.place_of_id(id) {
                self.items.remove(row);
                self.approvals.item_removed(row);
            }
            self.streamed.retain(|known| known != id);
        }
        pieces[first].clone()
    }

    fn finish(&mut self, mut item: Item, at: Moment) -> bool {
        item.seen = Some(Seen::at(at.clock));
        match &item.content {
            Content::Assistant(text) => {
                let response = item.response_id.clone().or_else(|| self.response.clone());
                let open = self.open_text.take().map(|open| open.id);
                let grown = open.or_else(|| {
                    let streamed = self.streamed.clone();
                    streamed.into_iter().rev().find(|id| {
                        self.items.place_of_id(id).is_some_and(|at| {
                            let known = &self.items[at];
                            known.response_id == response
                                && known.content == Content::Assistant(text.clone())
                        })
                    })
                });
                let Some(grown) = grown else {
                    item.response_id = response;
                    self.upsert(item);
                    return true;
                };
                let grown = self.join_fragments(grown, &response, text);
                self.streamed.retain(|id| id != &grown);
                let known = self.items.place_of_id(&item.id).is_some();
                let Some(row) = self.items.place_of_id(&grown) else {
                    self.upsert(item);
                    return true;
                };
                if known {
                    self.items.remove(row);
                    self.approvals.item_removed(row);
                    self.upsert(item);
                } else {
                    let grown = &self.items[row];
                    item.response_id = item.response_id.or_else(|| grown.response_id.clone());
                    item.created_at = item.created_at.or(grown.created_at);
                    if let (Some(seen), Some(grown)) = (&mut item.seen, grown.seen) {
                        seen.first = grown.first;
                    }
                    self.items.set(row, item);
                }
                true
            }
            Content::Call { .. } => {
                self.open_text = None;
                let key = item.call_key().to_owned();
                if !self.calls.contains_key(&key) {
                    self.calls.insert(
                        key.clone(),
                        CallTime {
                            start: at.clock,
                            end: None,
                        },
                    );
                    self.calls_touched.push(key);
                }
                item.response_id = item.response_id.or_else(|| self.response.clone());
                self.upsert(item);
                true
            }
            Content::Output { call_id, .. } => {
                if let Some(call) = call_id
                    && let Some(time) = self.calls.get_mut(call)
                    && time.end.is_none()
                {
                    time.end = Some(at.clock);
                    self.calls_touched.push(call.clone());
                }
                item.response_id = item.response_id.or_else(|| self.response.clone());
                self.upsert(item);
                true
            }
            Content::User(..) => {
                self.open_text = None;
                item.response_id = item.response_id.or_else(|| Some(item.id.clone()));
                self.upsert(item);
                true
            }
            Content::Error(_) => {
                self.open_text = None;
                item.response_id = item
                    .response_id
                    .or_else(|| self.response.clone())
                    .or_else(|| Some(item.id.clone()));
                self.upsert(item);
                true
            }
            Content::Other => false,
        }
    }

    /// Whether a row shows a call still running, whose time moves: only
    /// the live turn's trailing calls without output do
    /// (`trailingLiveToolCallIds`, `renderItems.ts:1899-1924`).
    pub fn has_running_call(&self) -> bool {
        if !self.is_live() {
            return false;
        }
        let last = self
            .bubbles()
            .into_iter()
            .rfind(|bubble| !matches!(bubble, Bubble::Approval(_)));
        matches!(last, Some(Bubble::Assistant(bubble)) if bubble.runs_a_call())
    }

    /// Stops treating the session as followed once its stream ended: its
    /// status stays as last known, so the Working row stays and a turn it
    /// reads as working stays unfolded, but no call runs on, since nothing
    /// will say when it stops.
    pub fn stop_following(&mut self) {
        self.followed = false;
        self.open_text = None;
    }

    /// Stops following because the stream was lost, not closed: the turn
    /// it followed fails, so its calls without output read failed
    /// (`renderItems.ts:2005-2008`).
    pub fn stream_failed(&mut self) {
        self.stop_following();
        self.failed = true;
    }

    /// Why the viewer may only read the session, if they may: a session its
    /// labels close to everyone comes first, then a viewer with read access
    /// (`isComposerReadOnly`, `useSessionHarnessPickerProps.ts:33-39`;
    /// `readOnlyReasonForSessionLabels`, `sessionCapabilities.ts:124-147`).
    pub fn read_only(&self) -> Option<ReadOnly> {
        let label = |key: &str| self.labels.get(key).map(String::as_str);
        let wrapper = label("omnigent.wrapper");
        let resumable_side_chat = wrapper == Some("codex-native-ui-subagent")
            && label("omnigent.codex_native.agent_nickname") == Some("Side chat")
            && label("omnigent.codex_native.side_chat_resume") == Some("true");
        if label("omnigent.closed") == Some("true") && !resumable_side_chat {
            Some(ReadOnly::Closed)
        } else if wrapper == Some("claude-code-native-ui-subagent") {
            Some(ReadOnly::SubAgent)
        } else if self.permission_level == Some(1) {
            Some(ReadOnly::Viewer)
        } else {
            None
        }
    }

    /// Takes what the session's list row says it waits for in the agent's
    /// terminal, `listed` when the row reads running. The stream drops
    /// the reason on a new connection and the snapshot has none
    /// (research spec #19 §4), so the row stands in until the stream
    /// reports a status of its own; after that, only a row that has
    /// changed since the stream's last status is newer than it. Says
    /// whether the reason changed.
    pub fn seed_blocked_on(&mut self, listed: Option<String>) -> bool {
        self.listed.clone_from(&listed);
        if self.status_streamed {
            if listed == self.listed_at_status {
                return false;
            }
            self.listed_at_status.clone_from(&listed);
        }
        if self.blocked_on == listed {
            return false;
        }
        self.blocked_on = listed;
        true
    }

    /// Takes over what `old`, this session's transcript before its
    /// snapshot was read again, knew of its terminal wait: a status the
    /// stream reported there is still newer than the list row, which the
    /// new connection does not repeat.
    pub fn keep_terminal_wait(&mut self, old: &Transcript) {
        self.blocked_on.clone_from(&old.blocked_on);
        self.status_streamed = old.status_streamed;
        self.listed.clone_from(&old.listed);
        self.listed_at_status.clone_from(&old.listed_at_status);
    }

    /// What the session waits for in the agent's terminal while it works
    /// on a turn, if it does.
    pub fn blocked_on(&self) -> Option<&str> {
        self.blocked_on.as_deref().filter(|_| self.is_working())
    }

    /// Whether the session's last known status is working on a turn:
    /// `running` or `waiting` (`computeIsWorking`,
    /// `chatBubbleParts.tsx:644-646`).
    pub fn is_working(&self) -> bool {
        matches!(
            self.status,
            Some(SessionStatus::Running | SessionStatus::Waiting)
        ) && !self.settled
    }

    /// Whether the session works on a turn now and its stream still
    /// reports on it: only then do calls spin.
    pub fn is_live(&self) -> bool {
        self.followed && self.is_working()
    }

    /// Whether a turn runs now, as its stream reports: a session that only
    /// waits on background work takes a queued follow-up
    /// (`maybeFlushQueuedHead`, `chatStore.ts:2775-2783`).
    pub fn is_running(&self) -> bool {
        self.followed && matches!(self.status, Some(SessionStatus::Running)) && !self.settled
    }

    /// Which of `bubbles` keeps its message actions shown without a
    /// pointer over it: the last message, when the agent wrote it and the
    /// session is idle (`actionsPersistent`, `Transcript.tsx:943-961`,
    /// `:1575-1577`). System notes are not messages.
    pub fn kept_actions(&self, bubbles: &[Bubble]) -> Option<usize> {
        if self.is_working() {
            return None;
        }
        let last = bubbles
            .iter()
            .rposition(|bubble| !matches!(bubble, Bubble::System { .. }))?;
        matches!(bubbles[last], Bubble::Assistant(_)).then_some(last)
    }

    /// Whether nothing in it is drawn: the official empty state shows then,
    /// even when the session holds items such as its terminal's
    /// `resource_event`.
    pub fn is_empty(&self) -> bool {
        self.bubbles().is_empty()
    }

    /// The rows, top to bottom, with no time on a running call.
    pub fn bubbles(&self) -> Vec<Bubble> {
        self.bubbles_at(f64::NAN)
    }

    /// The rows, top to bottom, with each call seen live timed up to
    /// `clock` while it runs ([`Moment::clock`]). An answered approval
    /// goes back into the turn it arrived in, or stands alone where it
    /// arrived when it has no turn; pending ones come last (`stripPendingElicitations`,
    /// `chatBubbleParts.tsx:576-618`).
    pub fn bubbles_at(&self, clock: f64) -> Vec<Bubble> {
        self.rows_from_top(clock, 0).to_vec()
    }

    /// Which row of `bubbles` keeps its message actions shown, as
    /// [`Self::kept_actions`] tells, reading from the last row up.
    pub fn kept_actions_in(&self, bubbles: &Bubbles) -> Option<usize> {
        if self.is_working() {
            return None;
        }
        let len = bubbles.len();
        let (back, last) = bubbles
            .iter()
            .rev()
            .enumerate()
            .find(|(_, bubble)| !matches!(bubble, Bubble::System { .. }))?;
        matches!(last, Bubble::Assistant(_)).then_some(len - 1 - back)
    }

    /// Whether a row of `bubbles` shows a call still running, as
    /// [`Self::has_running_call`] tells.
    pub fn runs_a_call(&self, bubbles: &Bubbles) -> bool {
        self.is_live()
            && matches!(bubbles.last_message(), Some((_, Bubble::Assistant(bubble)))
                if bubble.runs_a_call())
    }
}

/// A row of the transcript.
#[derive(Clone, Debug, PartialEq)]
pub enum Bubble {
    /// The viewer's message, in a bubble at the end edge: its text as
    /// sent, and when the server stamped it.
    User {
        id: String,
        text: String,
        attachments: Vec<Attachment>,
        created_at: Option<f64>,
    },
    /// A runtime `[System: …]` note, as a muted centred marker
    /// (`components/blocks/SystemMessage.tsx`).
    System {
        id: String,
        kind: NoteKind,
        label: String,
        has_body: bool,
    },
    /// The agent's work for one response.
    Assistant(AssistantBubble),
    /// A tool call waiting for the viewer's approval, or answered.
    Approval(Approval),
    /// A recorded failure, as the official error pill
    /// (`ErrorBanner`, `StatusBlocks.tsx:316`).
    Error { id: String, notice: ErrorNotice },
}

/// What an error pill says: its headline, and the message it unfolds to.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorNotice {
    pub headline: String,
    pub message: String,
    /// A neutral notice rather than a failure.
    pub neutral: bool,
}

impl ErrorNotice {
    /// The official headline and message for `failure`
    /// (`errorHeadline` and the Message text, `StatusBlocks.tsx:155-161,
    /// 351-358`; `structuredErrorFields`, `lib/blocks.ts:500-524`).
    pub fn of(failure: &Failure, agent: Option<&str>) -> Self {
        let title = failure.title.clone().or_else(|| {
            let agent = agent.map(str::trim).filter(|agent| !agent.is_empty())?;
            (!failure.info && is_agent_turn_error(failure))
                .then(|| t!("transcript.turn_error", agent = capitalize(agent)).to_string())
        });
        let headline = title
            .or_else(|| failure_description(&failure.code))
            .unwrap_or_else(|| {
                if failure.info {
                    t!("transcript.error_notice").to_string()
                } else {
                    t!("transcript.error_unknown").to_string()
                }
            });
        let parsed = without_diagnostics(&failure.message);
        let mut parts = Vec::new();
        if let Some(cause) = &failure.cause {
            parts.push(cause.clone());
        }
        if let Some(remediation) = &failure.remediation {
            parts.push(t!("transcript.error_try_this", step = remediation).to_string());
        }
        if failure.cause.is_none() && !parsed.is_empty() && parsed != headline {
            parts.push(parsed.clone());
        }
        if parts.is_empty() {
            parts.push(if !parsed.is_empty() {
                parsed
            } else if !failure.code.is_empty() {
                failure.code.clone()
            } else {
                headline.clone()
            });
        }
        Self {
            message: parts.join("\n\n"),
            headline,
            neutral: failure.info
                || matches!(
                    failure.code.as_str(),
                    "budget_exhausted" | "codex_compaction_model_failed"
                ),
        }
    }
}

/// `isAgentTurnError` (`lib/blocks.ts:526-538`).
fn is_agent_turn_error(failure: &Failure) -> bool {
    const TURN: [&str; 6] = [
        "native_turn_error",
        "codex_turn_error",
        "executor_error",
        "unknown_error",
        "response_failed",
        "RuntimeError",
    ];
    const SPECIFIC: [&str; 11] = [
        "connection_error",
        "context_length_exceeded",
        "output_limit_exceeded",
        "rate_limit_exceeded",
        "codex_thread_reset",
        "session_agent_missing",
        "harness_not_configured",
        "internal_error",
        "wrong_replica",
        "native_policy_not_enforced",
        "native_prompt_not_recorded",
    ];
    if failure.source == "tool" {
        return false;
    }
    let code = failure.code.as_str();
    if TURN.contains(&code) {
        return true;
    }
    let infrastructure = [
        "runner_",
        "host_",
        "workspace_",
        "terminal_",
        "required_terminal_",
        "native_terminal_",
    ]
    .iter()
    .any(|prefix| code.starts_with(prefix));
    if SPECIFIC.contains(&code) || infrastructure {
        return false;
    }
    matches!(failure.source.as_str(), "harness" | "llm" | "execution")
}

/// The agent's name as the headline gives it: its root name, its first
/// letter capitalised (`agentRootName`, `capitalizeAgentName`).
fn capitalize(agent: &str) -> String {
    let mut chars = agent.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The sentence for a known failure code (`FAILURE_CODE_DESCRIPTIONS`,
/// `StatusBlocks.tsx:78-122`).
fn failure_description(code: &str) -> Option<String> {
    const CODES: [&str; 26] = [
        "required_terminal_exited",
        "terminal_launch_failed",
        "runner_error",
        "runner_disconnected",
        "session_recovery_failed",
        "runner_unavailable",
        "connection_error",
        "context_length_exceeded",
        "output_limit_exceeded",
        "executor_error",
        "workspace_missing",
        "session_agent_missing",
        "codex_thread_reset",
        "codex_turn_error",
        "databricks_sign_in_pending",
        "agent_startup_pending",
        "databricks_sign_in_completed",
        "codex_thread_not_started",
        "native_turn_error",
        "native_prompt_not_recorded",
        "rate_limit_exceeded",
        "transient_upstream_error",
        "budget_exhausted",
        "codex_compaction_model_failed",
        "codex_provider_auth_failed",
        "host_disk_full",
    ];
    CODES
        .contains(&code)
        .then(|| t!(format!("transcript.failure.{code}")).to_string())
}

/// The message without the terminal diagnostics a launcher appends
/// (`parseErrorMessage`, `StatusBlocks.tsx:176-226`); those sections are
/// not drawn here.
fn without_diagnostics(message: &str) -> String {
    let mut kept = Vec::new();
    for line in message.lines() {
        let heading = line.trim().to_lowercase();
        if heading == "terminal diagnostics:"
            || heading == "lifecycle diagnostics:"
            || heading.starts_with("last captured output:")
            || heading.starts_with("last captured terminal output:")
        {
            break;
        }
        kept.push(line);
    }
    kept.join("\n").trim().to_owned()
}

impl Bubble {
    /// Whether `other`, this row in a later reading of the rows, draws as
    /// this one did, so its height as laid out still holds: the same
    /// items, cards and calls' outputs. A live turn always counts as
    /// changed: its running calls' time moves.
    pub fn draws_as(&self, other: &Bubble) -> bool {
        match (self, other) {
            (Self::Assistant(old), Self::Assistant(new)) => old.draws_as(new),
            (old, new) => old == new,
        }
    }

    /// The server id the row is keyed by.
    pub fn key(&self) -> String {
        match self {
            Self::User { id, .. } | Self::System { id, .. } | Self::Error { id, .. } => id.clone(),
            Self::Assistant(assistant) => assistant
                .items
                .first()
                .map(|item| item.id.clone())
                .unwrap_or_default(),
            Self::Approval(approval) => approval.id().to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssistantBubble {
    items: Vec<Item>,
    /// The turn's answered approvals, each with the number of its items
    /// before it.
    approvals: Vec<(usize, Approval)>,
    /// Its calls' outputs, in the order of the items.
    outputs: Vec<Item>,
    /// When each of its calls seen live started and ended, by its key.
    calls: HashMap<String, CallTime>,
    /// Now, on [`Moment::clock`], for the time of a call still running.
    clock: f64,
    /// The newest bubble of a session that is working on it.
    live: bool,
    /// Whether the session's stream still reports on it: only then does a
    /// call of the live tail run.
    followed: bool,
    /// The live turn whose stream was lost: its calls without output
    /// failed.
    failed: bool,
    /// The turn ended interrupted.
    interrupted: bool,
    counts: EditCounts,
}

impl AssistantBubble {
    fn draws_as(&self, other: &AssistantBubble) -> bool {
        !self.live
            && !other.live
            && self.followed == other.followed
            && self.failed == other.failed
            && self.interrupted == other.interrupted
            && self.items == other.items
            && self.approvals == other.approvals
            && self.outputs == other.outputs
    }

    /// Whether one of its rows is a call still running.
    fn runs_a_call(&self) -> bool {
        self.parts()
            .iter()
            .any(|part| matches!(part, Part::Tool(row) if row.state == ToolState::Running))
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Whether the turn ended interrupted, which the official bubble marks
    /// under its content (`chatBubbleParts.tsx:1782-1790`).
    pub fn is_interrupted(&self) -> bool {
        self.interrupted
    }

    fn response(&self) -> Option<&str> {
        self.items
            .iter()
            .find_map(|item| item.response_id.as_deref())
    }

    fn output(&self, call: &Item) -> Option<Arc<str>> {
        let id = call.call_id()?;
        self.outputs.iter().find_map(|item| match &item.content {
            Content::Output {
                call_id: Some(of),
                output,
            } if of == id => Some(output.clone()),
            _ => None,
        })
    }

    /// What the bubble shows, top to bottom. A finished turn with text and
    /// tool work folds each run of work under `Worked for …`; otherwise a
    /// run of finished calls folds to its summary (`Ran 1 shell command`),
    /// and a live turn's trailing calls stay as rows.
    ///
    /// An answered approval is part of the turn's work and folds with it,
    /// unless nothing came after it: the turn's latest news stays shown
    /// (`partitionTurn`, `latestNewsStart`, `BlockRenderer.tsx:509-603`).
    pub fn parts(&self) -> Vec<Part> {
        let mut cards = self.approvals.iter().peekable();
        let mut entries: Vec<Entry> = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            while let Some((_, approval)) = cards.next_if(|(at, _)| *at <= index) {
                entries.push(Entry::Approval(approval));
            }
            match &item.content {
                Content::Assistant(_) => entries.push(Entry::Text(item)),
                Content::Call { .. } => entries.push(Entry::Call(item)),
                _ => {}
            }
        }
        entries.extend(cards.map(|(_, approval)| Entry::Approval(approval)));
        let settled = entries
            .iter()
            .rposition(|e| !matches!(e, Entry::Approval(_)))
            .map_or(0, |last| last + 1);
        let (settled, latest) = entries.split_at(settled);
        let has_text = settled.iter().any(|e| matches!(e, Entry::Text(_)));
        let has_work = settled.iter().any(|e| !matches!(e, Entry::Text(_)));
        if !self.live && has_text && has_work {
            let mut parts = self.folded(settled);
            parts.extend(latest.iter().filter_map(Entry::approval_part));
            return parts;
        }
        self.sequence(&entries)
    }

    /// Whether the bubble keeps room for the message actions under it
    /// (copy and link, shown on hover; out of this slice). A live bubble
    /// always has them; a finished one only with text, since a turn of work
    /// alone draws its fold only (`rendersOnlyWorkedFold`,
    /// `BlockRenderer.tsx:208-223`).
    pub fn has_actions(&self) -> bool {
        self.live
            || self
                .items
                .iter()
                .any(|item| matches!(item.content, Content::Assistant(_)))
    }

    /// What the bubble's Copy writes: the source of each of its messages as
    /// the server holds it, joined by a blank line as the official
    /// `collectBubbleMarkdown` joins them (`chatBubbleParts.tsx:251-257`),
    /// and left untrimmed (D11-6). `None` when the bubble has no text.
    pub fn copy_text(&self) -> Option<String> {
        let texts: Vec<&str> = self
            .items
            .iter()
            .filter_map(|item| match &item.content {
                Content::Assistant(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        (!texts.is_empty() && texts.iter().any(|text| !text.is_empty())).then(|| texts.join("\n\n"))
    }

    /// When the bubble's newest item was stamped, its calls' outputs
    /// included (`groupCreatedAtS`, `renderItems.ts:1171-1178`).
    pub fn created_at(&self) -> Option<f64> {
        self.items
            .iter()
            .chain(self.outputs.iter().filter(|output| {
                output
                    .output_of()
                    .is_some_and(|call| self.items.iter().any(|item| item.call_id() == Some(call)))
            }))
            .filter_map(|item| item.created_at)
            .reduce(f64::max)
    }

    fn folded(&self, entries: &[Entry]) -> Vec<Part> {
        let runs = entries
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                !matches!(e, Entry::Text(_))
                    && (*i == 0 || matches!(entries[i - 1], Entry::Text(_)))
            })
            .count();
        let seconds = (runs == 1).then(|| self.worked_for()).flatten();
        let mut parts = Vec::new();
        let mut index = 0;
        while index < entries.len() {
            match entries[index] {
                Entry::Text(item) => {
                    parts.push(text_part(item));
                    index += 1;
                }
                Entry::Call(_) | Entry::Approval(_) => {
                    let key = entries[index].key().to_owned();
                    let mut work = Vec::new();
                    while index < entries.len() {
                        match entries[index] {
                            Entry::Text(_) => break,
                            Entry::Approval(approval) => {
                                work.push(Part::Approval(approval.clone()));
                                index += 1;
                            }
                            Entry::Call(_) => {
                                let start = index;
                                while index < entries.len()
                                    && matches!(entries[index], Entry::Call(_))
                                {
                                    index += 1;
                                }
                                self.run(&entries[start..index], false, false, &mut work);
                            }
                        }
                    }
                    parts.push(Part::Worked {
                        key,
                        seconds,
                        parts: work,
                    });
                }
            }
        }
        parts
    }

    /// The turn's span, first item to last, on one clock: the page's when
    /// the stream showed all of it, else the server's when it stamped all
    /// of it, else none (`turnWorkedForS`, `renderItems.ts:1487-1517`).
    fn worked_for(&self) -> Option<f64> {
        if self.items.len() < 2 {
            return None;
        }
        let entries: Vec<&Item> = self
            .items
            .iter()
            .chain(self.outputs.iter().filter(|output| {
                output
                    .output_of()
                    .is_some_and(|call| self.items.iter().any(|item| item.call_id() == Some(call)))
            }))
            .collect();
        let span = |stamps: Option<Vec<(f64, f64)>>| {
            let stamps = stamps?;
            let low = stamps
                .iter()
                .map(|(first, _)| *first)
                .fold(f64::INFINITY, f64::min);
            let high = stamps
                .iter()
                .map(|(_, last)| *last)
                .fold(f64::NEG_INFINITY, f64::max);
            (high >= low).then_some(high - low)
        };
        let page = entries
            .iter()
            .map(|item| item.seen.map(|seen| (seen.first, seen.last)))
            .collect();
        let server = entries
            .iter()
            .map(|item| item.created_at.map(|at| (at, at)))
            .collect();
        span(page).or_else(|| span(server))
    }

    fn sequence(&self, entries: &[Entry]) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut index = 0;
        while index < entries.len() {
            match entries[index] {
                Entry::Text(item) => {
                    parts.push(text_part(item));
                    index += 1;
                }
                Entry::Approval(approval) => {
                    parts.push(Part::Approval(approval.clone()));
                    index += 1;
                }
                Entry::Call(_) => {
                    let start = index;
                    while index < entries.len() && matches!(entries[index], Entry::Call(_)) {
                        index += 1;
                    }
                    let trailing = entries[index..]
                        .iter()
                        .all(|e| matches!(e, Entry::Approval(_)));
                    let streaming = self.live && trailing;
                    let tail = streaming && index == entries.len();
                    self.run(&entries[start..index], streaming, tail, &mut parts);
                }
            }
        }
        parts
    }

    /// One run of calls: finished calls fold to their summary, calls still
    /// running and the live tail stay as rows (`partitionToolRun`,
    /// `BlockRenderer.tsx:861-881`). A run an answered approval follows is
    /// not the tail, though its calls may still run.
    fn run(&self, run: &[Entry], streaming: bool, tail: bool, parts: &mut Vec<Part>) {
        let tail_start = if tail {
            run.len().saturating_sub(STREAMING_TAIL)
        } else {
            run.len()
        };
        let mut group: Vec<(&Item, ToolRow)> = Vec::new();
        let flush = |group: &mut Vec<(&Item, ToolRow)>, parts: &mut Vec<Part>| {
            if let Some((first, _)) = group.first() {
                parts.push(Part::Run {
                    key: format!("run-{}", first.id),
                    summary: RunSummary::of(group.iter().map(|(item, _)| *item)),
                    rows: group.drain(..).map(|(_, row)| row).collect(),
                });
            }
        };
        for (index, entry) in run.iter().enumerate() {
            let Entry::Call(item) = entry else { continue };
            let row = self.tool_row(item, streaming);
            if index >= tail_start || row.state == ToolState::Running {
                flush(&mut group, parts);
                parts.push(Part::Tool(row));
            } else {
                group.push((item, row));
            }
        }
        flush(&mut group, parts);
    }

    fn tool_row(&self, item: &Item, streaming: bool) -> ToolRow {
        let Content::Call {
            name, arguments, ..
        } = &item.content
        else {
            unreachable!("tool rows are made from calls");
        };
        let output = self.output(item);
        let state = if output.is_some() {
            ToolState::Done
        } else if self.failed {
            ToolState::Failed
        } else if streaming && self.followed {
            ToolState::Running
        } else {
            ToolState::NoOutput
        };
        let key = item.call_key();
        let time = self.calls.get(key);
        let duration = match state {
            ToolState::Done => time.and_then(|time| Some(time.end? - time.start)),
            ToolState::Running => time.map(|time| self.clock - time.start),
            ToolState::NoOutput | ToolState::Failed => None,
        };
        let counts = output
            .as_ref()
            .and_then(|output| self.counts.of(key, name, arguments, output));
        ToolRow {
            key: key.to_owned(),
            name: name.clone(),
            icon: ToolIcon::of(name),
            title: ToolTitle::of(name, arguments),
            linked: ToolTitle::file_path(name, arguments).is_some(),
            counts,
            state,
            duration: duration.filter(|seconds| seconds.is_finite()),
            arguments: arguments.clone(),
            output,
        }
    }
}

/// An edit's added and removed lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineCounts {
    pub additions: usize,
    pub removals: usize,
}

/// Each finished edit's counts by its call key, kept while its arguments
/// and output stay the same: reading them parses the output and diffs the
/// edit, too slow for every frame. Shared by a transcript and its bubbles.
#[derive(Clone, Default)]
struct EditCounts(Arc<Mutex<HashMap<String, KnownCounts>>>);

struct KnownCounts {
    arguments: Arc<Value>,
    output: Arc<str>,
    counts: Option<LineCounts>,
}

impl EditCounts {
    fn of(
        &self,
        key: &str,
        name: &str,
        arguments: &Arc<Value>,
        output: &Arc<str>,
    ) -> Option<LineCounts> {
        let mut known = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(seen) = known.get(key)
            && Arc::ptr_eq(&seen.arguments, arguments)
            && Arc::ptr_eq(&seen.output, output)
        {
            return seen.counts;
        }
        let counts = line_counts(name, arguments, output);
        known.insert(
            key.to_owned(),
            KnownCounts {
                arguments: arguments.clone(),
                output: output.clone(),
                counts,
            },
        );
        counts
    }
}

/// A cache, so two transcripts are equal whatever it holds.
impl PartialEq for EditCounts {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for EditCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EditCounts")
    }
}

#[cfg(test)]
thread_local! {
    /// How many edits [`line_counts`] has read on this thread.
    static LINE_DIFFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A finished edit's counts, once its output says it applied; none for a
/// failed or unchanged edit, nor for counts that do not measure the change
/// (`fileEditLineCounts`, `lib/toolResultSummary.ts:47-54`).
fn line_counts(name: &str, arguments: &Value, output: &str) -> Option<LineCounts> {
    #[cfg(test)]
    LINE_DIFFS.with(|count| count.set(count.get() + 1));
    if !edit_diff::is_file_edit(name)
        || edit_diff::edit_error(output).is_some()
        || !edit_diff::edit_applied(name, output)
    {
        return None;
    }
    let diff = edit_diff::file_edit_diff(name, arguments, Some(output))?;
    if diff.per_match || diff.inexact || diff.file.additions + diff.file.removals == 0 {
        return None;
    }
    Some(LineCounts {
        additions: diff.file.additions,
        removals: diff.file.removals,
    })
}

#[derive(Clone, Copy)]
enum Entry<'a> {
    Text(&'a Item),
    Call(&'a Item),
    Approval(&'a Approval),
}

impl Entry<'_> {
    fn key(&self) -> &str {
        match self {
            Self::Text(item) | Self::Call(item) => &item.id,
            Self::Approval(approval) => approval.id(),
        }
    }

    fn approval_part(&self) -> Option<Part> {
        match self {
            Self::Approval(approval) => Some(Part::Approval((*approval).clone())),
            _ => None,
        }
    }
}

fn text_part(item: &Item) -> Part {
    let text = match &item.content {
        Content::Assistant(text) => text.clone(),
        _ => String::new(),
    };
    Part::Text {
        id: item.id.clone(),
        text,
    }
}

/// A row inside an assistant bubble.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text {
        id: String,
        text: String,
    },
    Tool(ToolRow),
    /// A run of finished calls folded to one line, which opens to their
    /// rows.
    Run {
        key: String,
        summary: RunSummary,
        rows: Vec<ToolRow>,
    },
    /// A finished turn's work folded under `Worked for …`, which opens to
    /// it; `seconds` is `None` when the turn's time cannot be given to
    /// this run alone.
    Worked {
        key: String,
        seconds: Option<f64>,
        parts: Vec<Part>,
    },
    /// An answered approval, where it arrived in the turn.
    Approval(Approval),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolRow {
    /// The call's call id, or its item id when it has none.
    pub key: String,
    /// The tool's name, as the call gives it.
    pub name: String,
    pub icon: ToolIcon,
    pub title: ToolTitle,
    /// Whether the title's body is the file the call targets, drawn as a
    /// link (`ToolTitleBody`, `ToolCard.tsx:586-620`).
    pub linked: bool,
    /// A finished edit's added and removed line counts (`+4 -2`).
    pub counts: Option<LineCounts>,
    pub state: ToolState,
    /// Seconds from the call to its output, or so far while it runs;
    /// known only for calls seen live (`ToolCard.tsx:162-163`,
    /// `renderItems.ts:2000-2003`).
    pub duration: Option<f64>,
    pub arguments: Arc<Value>,
    /// The call's output, once it came.
    pub output: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    Running,
    Done,
    /// The turn ended with no output recorded.
    NoOutput,
    /// The turn failed before the call answered (`output-error`,
    /// `renderItems.ts:2005-2008`).
    Failed,
}

/// The glyph of a finished call (`iconForTool`, `lib/toolIcon.ts:40-66`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolIcon {
    Terminal,
    File,
    Search,
    Globe,
    Wrench,
}

impl ToolIcon {
    fn of(name: &str) -> Self {
        let name = strip_omnigent(name);
        match category(name, &Value::Null) {
            Some(RunCategory::Shell) => Self::Terminal,
            Some(RunCategory::Read | RunCategory::Edit) => Self::File,
            Some(RunCategory::Search | RunCategory::List) => Self::Search,
            None if matches!(name, "web_search" | "web_fetch" | "web_read") => Self::Globe,
            None if name.starts_with("sys_terminal_") && name != "sys_terminal_close" => {
                Self::Terminal
            }
            None => Self::Wrench,
        }
    }
}

/// A call's title (`formatToolTitle`, `lib/toolTitle.ts:224-240`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolTitle {
    /// A shell call: its command's first line, in the mono face, and how
    /// many more lines the script has (`ShellCommandLine`).
    Command { line: String, more: usize },
    /// Any other call: its name made readable, and its key arguments.
    Named { verb: String, body: String },
}

impl ToolTitle {
    /// A file tool's verb and the one file it targets.
    fn file_path<'a>(name: &str, arguments: &'a Value) -> Option<(&'static str, &'a str)> {
        let verb = match strip_omnigent(name) {
            "sys_os_read" => "Read",
            "sys_os_write" => "Write",
            "sys_os_edit" => "Edit",
            _ => return None,
        };
        Some((verb, arguments["path"].as_str()?))
    }

    fn of(name: &str, arguments: &Value) -> Self {
        let bare = strip_omnigent(name);
        if category(bare, &Value::Null) == Some(RunCategory::Shell) {
            let command = arguments["command"].as_str().unwrap_or_default();
            return Self::Command {
                line: first_line(command),
                more: command
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .count()
                    .saturating_sub(1),
            };
        }
        if let Some((verb, path)) = Self::file_path(name, arguments) {
            return Self::Named {
                verb: verb.to_owned(),
                body: path.to_owned(),
            };
        }
        Self::Named {
            verb: humanize(bare),
            body: summarize(arguments),
        }
    }
}

/// What a folded run did, by kind (`formatToolRunLabel`,
/// `lib/toolTitle.ts:576-603`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunSummary {
    /// Each kind that occurs, in the official order, with its count.
    pub counts: Vec<(RunCategory, usize)>,
    /// Calls of no known kind.
    pub other: usize,
    pub total: usize,
}

impl RunSummary {
    fn of<'a>(calls: impl Iterator<Item = &'a Item>) -> Self {
        let mut counts: Vec<(RunCategory, usize)> = Vec::new();
        let (mut other, mut total) = (0, 0);
        for call in calls {
            let Content::Call {
                name, arguments, ..
            } = &call.content
            else {
                continue;
            };
            total += 1;
            match category(strip_omnigent(name), arguments) {
                Some(kind) => match counts.iter_mut().find(|(known, _)| *known == kind) {
                    Some((_, count)) => *count += 1,
                    None => counts.push((kind, 1)),
                },
                None => other += 1,
            }
        }
        counts.sort_by_key(|(kind, _)| *kind);
        Self {
            counts,
            other,
            total,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunCategory {
    Shell,
    List,
    Read,
    Edit,
    Search,
}

pub(super) fn strip_omnigent(name: &str) -> &str {
    name.strip_prefix("mcp__omnigent__").unwrap_or(name)
}

/// `toolCallCategory` (`lib/toolTitle.ts:533-545`): a shell `ls` lists and
/// a shell `cat` reads.
pub(super) fn category(name: &str, arguments: &Value) -> Option<RunCategory> {
    let kind = match name {
        "Bash" | "sys_os_shell" | "shell" | "local_shell" | "bash" => RunCategory::Shell,
        "Read" | "sys_os_read" | "read" => RunCategory::Read,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch" | "sys_os_edit"
        | "sys_os_write" | "edit" | "write" | "patch" => RunCategory::Edit,
        "Grep" | "Glob" | "WebSearch" | "web_search" | "grep" | "glob" => RunCategory::Search,
        "list" => RunCategory::List,
        _ => return None,
    };
    if kind == RunCategory::Shell {
        let command = arguments["command"].as_str().unwrap_or_default().trim();
        if command == "ls" || command.starts_with("ls ") {
            return Some(RunCategory::List);
        }
        if command == "cat" || command.starts_with("cat ") {
            return Some(RunCategory::Read);
        }
    }
    Some(kind)
}

/// A script's first line that is not a comment (`shellCommandPreview`,
/// `lib/toolTitle.ts:519-527`).
fn first_line(script: &str) -> String {
    let lines: Vec<&str> = script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let shown = lines
        .iter()
        .find(|line| !line.starts_with('#'))
        .or(lines.first())
        .copied()
        .unwrap_or_default();
    shown.trim_end_matches('\\').trim_end().to_owned()
}

/// Verbs a tool name may end with, moved to the front (`TRAILING_VERBS`,
/// `lib/toolTitle.ts:263-282`).
const TRAILING_VERBS: [&str; 16] = [
    "add", "cancel", "close", "create", "delete", "get", "launch", "read", "remove", "rename",
    "send", "set", "start", "stop", "update", "write",
];

/// `humanizeToolName` (`lib/toolTitle.ts:310-331`) for a tool of no MCP
/// server: `sys_scheduled_task_create` reads `Create scheduled task`.
fn humanize(tool: &str) -> String {
    let mut words = identifier_words(tool);
    if words.len() > 1 && words[0] == "sys" {
        words.remove(0);
    }
    if words.len() > 1
        && words
            .last()
            .is_some_and(|last| TRAILING_VERBS.contains(&last.as_str()))
        && !TRAILING_VERBS.contains(&words[0].as_str())
    {
        let last = words.pop().unwrap_or_default();
        words.insert(0, last);
    }
    let label = words.join(" ");
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => tool.to_owned(),
    }
}

fn identifier_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' || c == ' ' || c == '.' {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Up to three short argument values, as `summarizeArgs` lists them
/// (`lib/toolTitle.ts:374-383`), leaving out secrets.
fn summarize(arguments: &Value) -> String {
    const SECRET: [&str; 6] = ["token", "secret", "password", "key", "auth", "credential"];
    let Some(object) = arguments.as_object() else {
        return String::new();
    };
    object
        .iter()
        .filter(|(key, _)| {
            !identifier_words(key)
                .iter()
                .any(|word| SECRET.contains(&word.as_str()))
        })
        .filter_map(|(_, value)| {
            let text = value.as_str()?.trim();
            (!text.is_empty() && text.len() <= 200 && !text.contains('\n')).then(|| text.to_owned())
        })
        .take(3)
        .collect::<Vec<_>>()
        .join(" · ")
}

enum SystemNote {
    Hidden,
    Shown {
        kind: NoteKind,
        label: String,
        has_body: bool,
    },
}

/// What a `[System: …]` note reports, which picks its icon
/// (`KIND_ICON`, `components/blocks/SystemMessage.tsx:15-26`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    TaskCompleted,
    TaskFailed,
    TaskCancelled,
    TimerFired,
    TerminalIdle,
    Interrupted,
    Generic,
}

/// A user message that is a runtime `[System: …]` note, or Claude Code's
/// own interrupt record (`parseSystemMessage`, `lib/systemMessage.ts:94-180`).
/// Known notes get the official label; any other keeps its own text. A
/// resumed session's note and a sub-agent's wake-up are not drawn.
fn system_note(text: &str) -> Option<SystemNote> {
    let (first, body) = text.split_once('\n').unwrap_or((text, ""));
    let shown = |kind, label: String, body: &str| SystemNote::Shown {
        kind,
        label,
        has_body: !body.trim().is_empty(),
    };
    if matches!(
        first,
        "[Request interrupted by user]" | "[Request interrupted by user for tool use]"
    ) {
        return Some(shown(
            NoteKind::Interrupted,
            t!("transcript.system_note.interrupted").to_string(),
            "",
        ));
    }
    let inner = first.strip_prefix("[System: ")?.strip_suffix(']')?;
    if inner.is_empty() {
        return None;
    }
    if inner == "session resumed" || is_sub_agent_wake(inner) {
        return Some(SystemNote::Hidden);
    }
    if inner == "interrupted" {
        return Some(shown(
            NoteKind::Interrupted,
            t!("transcript.system_note.interrupted").to_string(),
            body,
        ));
    }
    let words: Vec<&str> = inner.split(' ').collect();
    match words.as_slice() {
        ["task", id, kind, status] if !id.is_empty() => {
            let kind = match *kind {
                "(tool)" => t!("transcript.system_note.tool"),
                "(sub_agent)" => t!("transcript.system_note.sub_agent"),
                "(client_tool)" => t!("transcript.system_note.client_tool"),
                _ => return Some(shown(NoteKind::Generic, inner.to_owned(), body)),
            };
            let (note, key, body) = match *status {
                "completed" => (
                    NoteKind::TaskCompleted,
                    "transcript.system_note.task_completed",
                    body,
                ),
                "failed" => (
                    NoteKind::TaskFailed,
                    "transcript.system_note.task_failed",
                    body,
                ),
                "cancelled" => (
                    NoteKind::TaskCancelled,
                    "transcript.system_note.task_cancelled",
                    "",
                ),
                _ => return Some(shown(NoteKind::Generic, inner.to_owned(), body)),
            };
            Some(shown(note, t!(key, kind = kind, id = id).to_string(), body))
        }
        ["background", "task", id, status] if !id.contains(char::is_whitespace) => {
            let (note, key) = match *status {
                "completed" => (
                    NoteKind::TaskCompleted,
                    "transcript.system_note.background_completed",
                ),
                "failed" => (
                    NoteKind::TaskFailed,
                    "transcript.system_note.background_failed",
                ),
                "cancelled" => (
                    NoteKind::TaskCancelled,
                    "transcript.system_note.background_cancelled",
                ),
                "finished" => (
                    NoteKind::Generic,
                    "transcript.system_note.background_finished",
                ),
                _ => return Some(shown(NoteKind::Generic, inner.to_owned(), body)),
            };
            Some(shown(note, t!(key).to_string(), body))
        }
        ["timer", id, "fired"] => Some(shown(
            NoteKind::TimerFired,
            t!("transcript.system_note.timer_fired", id = id).to_string(),
            body,
        )),
        ["terminal", id, "is", "idle"] => Some(shown(
            NoteKind::TerminalIdle,
            t!("transcript.system_note.terminal_idle", id = id).to_string(),
            "",
        )),
        _ => Some(shown(NoteKind::Generic, inner.to_owned(), body)),
    }
}

/// `sub-agent <name> finished (<status>) — <n> result(s) waiting in inbox.
/// Call sys_read_inbox to collect.` (`SUBAGENT_WAKE_RE`).
fn is_sub_agent_wake(inner: &str) -> bool {
    let Some(rest) = inner.strip_prefix("sub-agent ") else {
        return false;
    };
    let Some(tail) = rest
        .strip_suffix(" waiting in inbox. Call sys_read_inbox to collect.")
        .and_then(|rest| {
            rest.strip_suffix(" results")
                .or_else(|| rest.strip_suffix(" result"))
        })
    else {
        return false;
    };
    let Some((head, count)) = tail.rsplit_once(" — ") else {
        return false;
    };
    let named = ["completed", "failed", "cancelled"].iter().any(|status| {
        head.strip_suffix(&format!(" finished ({status})"))
            .is_some_and(|name| !name.is_empty())
    });
    named && !count.is_empty() && count.chars().all(|c| c.is_ascii_digit())
}

/// What a sub-agent is called: the part of its title after the agent's
/// prefix, else its title, the name its parent gave it or its agent's
/// (`subagentLabel.ts`).
pub fn sub_agent_label(
    title: Option<&str>,
    sub_agent_name: Option<&str>,
    agent_name: Option<&str>,
) -> String {
    let title = title
        .map(|title| title.strip_prefix("ui:").unwrap_or(title))
        .filter(|title| !title.is_empty());
    title
        .and_then(|title| title.split_once(':'))
        .map(|(_, rest)| rest)
        .filter(|rest| !rest.is_empty())
        .or(title)
        .or(sub_agent_name)
        .or(agent_name)
        .map(str::to_owned)
        .unwrap_or_else(|| t!("sub_agents.requested_link").to_string())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::transcript::approval::{Outcome, Status, Verdict};

    /// The JSON body of a fixture under `tests/fixtures/v0.24.0`.
    fn fixture_body(raw: &str) -> &str {
        raw.split_once("\r\n\r\n")
            .or_else(|| raw.split_once("\n\n"))
            .map(|(_, body)| body)
            .expect("a head and a body")
    }

    #[test]
    fn an_opened_session_reads_its_newest_page_oldest_first_and_keeps_its_cursor() {
        let snapshot: SessionSnapshot = serde_json::from_str(fixture_body(include_str!(
            "../../tests/fixtures/v0.24.0/session_slim.http"
        )))
        .expect("a slim snapshot");
        let page: ItemPage = serde_json::from_str(fixture_body(include_str!(
            "../../tests/fixtures/v0.24.0/items_newest_page.http"
        )))
        .expect("an item page");
        let transcript = Transcript::opened(snapshot, &page);
        let ids: Vec<&str> = transcript
            .items()
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(ids.len(), 100);
        assert_eq!(
            ids[0], "54e7bb6949024fb2be7531d902c68cab",
            "the oldest first"
        );
        assert_eq!(
            ids[99], "82ad891f8bfa40a4b636b5637ae4728f",
            "the newest last"
        );
        assert_eq!(
            transcript.older_page(),
            Some("54e7bb6949024fb2be7531d902c68cab"),
            "the page's last_id while has_more"
        );

        let last: ItemPage = serde_json::from_str(fixture_body(include_str!(
            "../../tests/fixtures/v0.24.0/items_page4_last.http"
        )))
        .expect("the last page");
        let snapshot: SessionSnapshot = serde_json::from_str(fixture_body(include_str!(
            "../../tests/fixtures/v0.24.0/session_slim.http"
        )))
        .expect("a slim snapshot");
        assert_eq!(Transcript::opened(snapshot, &last).older_page(), None);
    }

    #[test]
    fn an_item_a_page_repeats_shows_once() {
        let item = serde_json::json!({
            "id": "a1", "type": "message", "status": "completed", "response_id": "r1",
            "role": "assistant", "content": [{"type": "output_text", "text": "Hi"}],
        });
        let page = ItemPage {
            data: vec![item.clone(), item],
            ..ItemPage::default()
        };
        let transcript = Transcript::opened(SessionSnapshot::default(), &page);
        assert_eq!(transcript.items().len(), 1);
    }

    #[test]
    fn an_older_page_goes_before_the_items_read_each_once_and_moves_the_cursor() {
        let page = |raw: &str| -> ItemPage {
            serde_json::from_str(fixture_body(raw)).expect("an item page")
        };
        let newest = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_newest.http"
        ));
        let mut transcript = Transcript::opened(SessionSnapshot::default(), &newest);
        assert_eq!(
            transcript.older_page(),
            Some("7a0000000000000000000000000000e6")
        );

        let mut older = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_2.http"
        ));
        // The server repeats an item the transcript holds: it shows once.
        older.data.insert(0, newest.data[99].clone());
        assert_eq!(transcript.prepend_older(&older), 100);
        let ids: Vec<&str> = transcript
            .items()
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(ids.len(), 200);
        assert_eq!(
            ids[0], "7a000000000000000000000000000082",
            "the oldest first"
        );
        assert_eq!(ids[99], "7a0000000000000000000000000000e5");
        assert_eq!(
            ids[100], "7a0000000000000000000000000000e6",
            "then those read"
        );
        assert_eq!(
            ids[199], "7a000000000000000000000000000149",
            "the newest last"
        );
        assert_eq!(
            transcript.older_page(),
            Some("7a000000000000000000000000000082"),
            "the older page's last_id"
        );

        let last = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_last.http"
        ));
        transcript.prepend_older(&last);
        assert_eq!(transcript.older_page(), None, "has_more false ends it");

        let mut transcript = Transcript::opened(SessionSnapshot::default(), &newest);
        let empty = ItemPage {
            has_more: true,
            ..ItemPage::default()
        };
        assert_eq!(transcript.prepend_older(&empty), 0);
        assert_eq!(transcript.older_page(), None, "an empty page ends it");
    }

    #[test]
    fn an_item_the_stream_showed_takes_its_place_in_the_older_page_that_holds_it() {
        let page = |raw: &str| -> ItemPage {
            serde_json::from_str(fixture_body(raw)).expect("an item page")
        };
        let newest = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_newest.http"
        ));
        let older = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_2.http"
        ));
        let mut transcript = Transcript::opened(SessionSnapshot::default(), &newest);
        let at = Moment { clock: 0. };
        // The stream names two items older than those read: a reply, by
        // its id, and a call under its live id, known by its call id.
        let reply = older.data[2].clone();
        assert_eq!(reply["id"], "7a0000000000000000000000000000e3");
        let mut call = older.data[0].clone();
        assert_eq!(call["call_id"], "call_paged_86");
        call["id"] = "fc_live_86".into();
        assert!(transcript.apply(SessionEvent::ItemDone(reply), at));
        assert!(transcript.apply(SessionEvent::ItemDone(call), at));
        assert!(transcript.apply(asked("elicit_1", "tool_call"), at));
        assert_eq!(transcript.items().len(), 102);

        assert_eq!(transcript.prepend_older(&older), 98, "two were held");
        let ids: Vec<&str> = transcript
            .items()
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        let mut expected: Vec<String> = older
            .data
            .iter()
            .chain(&newest.data)
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect();
        expected.sort();
        assert_eq!(ids, expected, "each once, oldest first");
        let card = transcript.approvals.pending().next().expect("the card");
        assert_eq!(card.at(), 200, "the card stays after the newest item");
    }

    #[test]
    fn a_new_reading_keeps_the_older_pages_read_before_it() {
        let page = |raw: &str| -> ItemPage {
            serde_json::from_str(fixture_body(raw)).expect("an item page")
        };
        let newest = page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_newest.http"
        ));
        let mut old = Transcript::opened(SessionSnapshot::default(), &newest);
        old.prepend_older(&page(include_str!(
            "../../tests/fixtures/v0.24.0/synthetic_items_paged_2.http"
        )));
        let ids = |transcript: &Transcript| -> Vec<String> {
            transcript
                .items()
                .iter()
                .map(|item| item.id.clone())
                .collect()
        };

        // Two items came: the newest page moved by two.
        let mut moved = newest.clone();
        let added = |id: &str, text: &str| {
            serde_json::json!({
                "id": id, "type": "message", "status": "completed", "response_id": "r-new",
                "role": "assistant", "content": [{"type": "output_text", "text": text}],
            })
        };
        moved.data.insert(0, added("7b02", "two"));
        moved.data.insert(0, added("7b03", "three"));
        moved.data.truncate(100);
        moved.last_id = moved.data[99]["id"].as_str().map(str::to_owned);
        let reading = old.caught_up(Transcript::opened(SessionSnapshot::default(), &moved));
        let mut expected = ids(&old);
        expected.extend(["7b02".to_owned(), "7b03".to_owned()]);
        assert_eq!(ids(&reading), expected, "each once, oldest first");
        assert_eq!(reading.older_page(), old.older_page(), "the cursor stays");

        // A reading that shares no item with the rows read keeps nothing.
        let mut apart = newest.clone();
        apart.data = (0..100)
            .map(|n| added(&format!("7c{n:02}"), "apart"))
            .collect();
        apart.last_id = Some("7c99".into());
        let reading = old.caught_up(Transcript::opened(SessionSnapshot::default(), &apart));
        assert_eq!(reading.items().len(), 100);
        assert_eq!(reading.older_page(), Some("7c99"));

        // Nothing read above the newest page: nothing to keep.
        let fresh = Transcript::opened(SessionSnapshot::default(), &newest);
        let reading = fresh.caught_up(Transcript::opened(SessionSnapshot::default(), &newest));
        assert_eq!(ids(&reading), ids(&fresh));
        assert_eq!(reading.older_page(), fresh.older_page());
    }

    fn call(id: &str, response: &str, name: &str, command: &str, at: f64) -> Item {
        Item {
            id: id.into(),
            response_id: Some(response.into()),
            created_at: Some(at),
            seen: None,
            content: Content::Call {
                call_id: Some(format!("call_{id}")),
                name: name.into(),
                arguments: Arc::new(serde_json::json!({ "command": command })),
            },
        }
    }

    fn output(id: &str, response: &str, call: &str, at: f64) -> Item {
        Item {
            id: id.into(),
            response_id: Some(response.into()),
            created_at: Some(at),
            seen: None,
            content: Content::Output {
                call_id: Some(format!("call_{call}")),
                output: "{}".into(),
            },
        }
    }

    fn text(id: &str, response: &str, text: &str, at: f64) -> Item {
        Item {
            id: id.into(),
            response_id: Some(response.into()),
            created_at: Some(at),
            seen: None,
            content: Content::Assistant(text.into()),
        }
    }

    #[test]
    fn a_user_message_keeps_its_images_and_files_in_the_order_sent() {
        let item = SnapshotItem {
            id: "u".into(),
            kind: "message".into(),
            response_id: Some("turn_u".into()),
            data: serde_json::json!({"role": "user", "content": [
                {"type": "input_image", "file_id": "img", "filename": "sunset.png"},
                {"type": "input_file", "file_id": "doc", "filename": "notes.txt"},
                {"type": "input_image", "image_url": "data:image/png;base64,AAAA"},
                {"type": "input_image", "image_url": "https://example.test/a.png"},
                {"type": "input_file", "file_id": "bare"},
                {"type": "input_text", "text": "Look"},
            ]}),
            ..Default::default()
        };
        let Content::User(text, attachments) = Item::from_snapshot(&item).content else {
            panic!("a user message")
        };
        assert_eq!(text, "Look");
        let shown: Vec<_> = attachments
            .iter()
            .map(|a| (a.image, a.name(), a.inline.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                (true, Some("sunset.png"), false),
                (false, Some("notes.txt"), false),
                (true, None, true),
                (true, None, false),
                (false, Some("bare"), false),
            ],
            "only a data:image URL is drawn inline, and a file is named by its id when it has no name"
        );
    }

    #[test]
    fn a_note_sent_with_a_file_is_the_viewers_message() {
        let mut item = user("u", "[System: interrupted]", 1.);
        item.content = Content::User(
            "[System: interrupted]".into(),
            vec![Attachment {
                image: false,
                file_id: Some("doc".into()),
                inline: None,
                filename: Some("notes.txt".into()),
            }],
        );
        let bubbles = transcript(vec![item], SessionStatus::Idle).bubbles();
        assert!(
            matches!(&bubbles[0], Bubble::User { attachments, .. } if attachments.len() == 1),
            "{bubbles:?}"
        );
    }

    fn transcript(items: Vec<Item>, status: SessionStatus) -> Transcript {
        let mut transcript = Transcript::from_snapshot(SessionSnapshot {
            id: "s".into(),
            status: Some(status),
            ..Default::default()
        });
        for item in items {
            transcript.upsert(item);
        }
        transcript
    }

    fn parts(transcript: &Transcript) -> Vec<Part> {
        match transcript.bubbles().pop() {
            Some(Bubble::Assistant(bubble)) => bubble.parts(),
            other => panic!("{other:?}"),
        }
    }

    fn user(id: &str, text: &str, at: f64) -> Item {
        Item {
            id: id.into(),
            response_id: Some(format!("turn_{id}")),
            created_at: Some(at),
            seen: None,
            content: Content::User(text.into(), Vec::new()),
        }
    }

    #[test]
    fn a_reply_copies_its_messages_sources_whole_and_takes_its_newest_time() {
        let session = transcript(
            vec![
                user("u", "Go", 1.),
                text("t1", "r", "  first\t\n", 2.),
                call("c", "r", "sys_os_shell", "ls", 3.),
                output("co", "r", "c", 7.),
                text("t2", "r", "second  \n", 4.),
            ],
            SessionStatus::Idle,
        );
        let bubbles = session.bubbles();
        let Bubble::Assistant(reply) = &bubbles[1] else {
            panic!("{bubbles:?}")
        };
        assert_eq!(
            reply.copy_text().as_deref(),
            Some("  first\t\n\n\nsecond  \n")
        );
        assert_eq!(reply.created_at(), Some(7.), "its call's output came last");
        assert_eq!(
            bubbles[0],
            Bubble::User {
                id: "u".into(),
                text: "Go".into(),
                attachments: Vec::new(),
                created_at: Some(1.),
            }
        );
        let work = transcript(
            vec![call("c", "r", "sys_os_shell", "ls", 3.)],
            SessionStatus::Idle,
        );
        let Bubble::Assistant(work) = &work.bubbles()[0] else {
            panic!()
        };
        assert_eq!(work.copy_text(), None, "a turn of work alone has no text");
    }

    #[test]
    fn only_an_idle_sessions_last_message_keeps_its_actions_when_the_agent_wrote_it() {
        let replied = vec![user("u", "Go", 1.), text("t", "r", "Done.", 2.)];
        let idle = transcript(replied.clone(), SessionStatus::Idle);
        assert_eq!(idle.kept_actions(&idle.bubbles()), Some(1));
        let running = transcript(replied.clone(), SessionStatus::Running);
        assert_eq!(running.kept_actions(&running.bubbles()), None);
        let mut asked = replied;
        asked.push(user("u2", "More", 3.));
        let asked = transcript(asked, SessionStatus::Idle);
        assert_eq!(asked.kept_actions(&asked.bubbles()), None);
    }

    #[test]
    fn a_live_turns_runs_fold_before_text_and_its_tail_stays_as_rows() {
        let live = transcript(
            vec![
                call("a", "r", "sys_os_shell", "ls -la", 1.),
                output("ao", "r", "a", 1.),
                text("t", "r", "Here.", 2.),
                call("b", "r", "sys_os_shell", "cat a\ncat b", 3.),
            ],
            SessionStatus::Running,
        );
        let parts = parts(&live);
        let Part::Run { key, summary, rows } = &parts[0] else {
            panic!("{parts:?}")
        };
        assert_eq!(key, "run-a");
        assert_eq!(
            summary,
            &RunSummary {
                counts: vec![(RunCategory::List, 1)],
                other: 0,
                total: 1,
            }
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].output.as_deref(), Some("{}"));
        let Part::Tool(row) = &parts[2] else {
            panic!("{parts:?}")
        };
        assert_eq!(
            row.title,
            ToolTitle::Command {
                line: "cat a".into(),
                more: 1
            }
        );
        assert_eq!(row.state, ToolState::Running);
        assert_eq!(row.icon, ToolIcon::Terminal);
    }

    #[test]
    fn a_finished_turn_with_two_runs_reads_worked_without_a_time() {
        let done = transcript(
            vec![
                call("a", "r", "sys_os_shell", "ls", 1.),
                text("t", "r", "One.", 2.),
                call("b", "r", "Read", "", 3.),
                text("u", "r", "Two.", 9.),
            ],
            SessionStatus::Idle,
        );
        let worked: Vec<Option<f64>> = parts(&done)
            .into_iter()
            .filter_map(|part| match part {
                Part::Worked { seconds, .. } => Some(seconds),
                _ => None,
            })
            .collect();
        assert_eq!(worked, [None, None]);
    }

    #[test]
    fn a_folded_turn_holds_its_runs_and_their_calls_with_their_outputs() {
        let done = transcript(
            vec![
                call("a", "r", "sys_os_shell", "ls", 1.),
                output("ao", "r", "a", 2.),
                call("b", "r", "sys_os_shell", "cat a", 3.),
                text("t", "r", "Done.", 4.),
            ],
            SessionStatus::Idle,
        );
        let parts = parts(&done);
        let Part::Worked {
            key, parts: work, ..
        } = &parts[0]
        else {
            panic!("{parts:?}")
        };
        assert_eq!(key, "a");
        let [Part::Run { key, rows, .. }] = work.as_slice() else {
            panic!("{work:?}")
        };
        assert_eq!(key, "run-a", "apart from the fold that holds it");
        let outputs: Vec<Option<&str>> = rows.iter().map(|row| row.output.as_deref()).collect();
        assert_eq!(outputs, [Some("{}"), None]);
        assert_eq!(rows[0].name, "sys_os_shell");
        assert_eq!(rows[1].arguments["command"], "cat a");
    }

    #[test]
    fn a_call_seen_again_with_another_item_id_keeps_one_row() {
        let mut live = transcript(
            vec![call("fc_1", "r", "sys_os_shell", "ls", 1.)],
            SessionStatus::Running,
        );
        let mut again = call("fc_1", "r", "sys_os_shell", "ls", 1.);
        again.id = "fc_2".into();
        live.upsert(again);
        assert_eq!(live.items().len(), 1);
        assert_eq!(live.items()[0].id, "fc_2");
    }

    #[test]
    fn a_user_message_finished_live_without_a_response_shows() {
        let mut live = transcript(Vec::new(), SessionStatus::Running);
        let item = serde_json::json!({
            "id": "msg_u",
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": "Hello" }],
        });
        assert!(live.apply(SessionEvent::ItemDone(item), Moment { clock: 0. },));
        let users: Vec<String> = live
            .bubbles()
            .into_iter()
            .filter_map(|bubble| match bubble {
                Bubble::User { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(users, ["Hello"]);
    }

    fn live(event: SessionEvent, transcript: &mut Transcript, clock: f64) {
        transcript.apply(event, Moment { clock });
    }

    fn live_item(value: serde_json::Value) -> SessionEvent {
        SessionEvent::ItemDone(value)
    }

    fn live_call(id: &str, call: Option<&str>) -> SessionEvent {
        let mut item = serde_json::json!({
            "id": id,
            "type": "function_call",
            "response_id": "r",
            "name": "sys_os_shell",
            "arguments": "{\"command\": \"ls\"}",
        });
        if let Some(call) = call {
            item["call_id"] = call.into();
        }
        live_item(item)
    }

    fn live_output(id: &str, call: Option<&str>) -> SessionEvent {
        let mut item = serde_json::json!({
            "id": id,
            "type": "function_call_output",
            "response_id": "r",
            "output": "{}",
        });
        if let Some(call) = call {
            item["call_id"] = call.into();
        }
        live_item(item)
    }

    fn tool_rows(transcript: &Transcript, clock: f64) -> Vec<ToolRow> {
        transcript
            .bubbles_at(clock)
            .into_iter()
            .filter_map(|bubble| match bubble {
                Bubble::Assistant(bubble) => Some(bubble.parts()),
                _ => None,
            })
            .flatten()
            .filter_map(|part| match part {
                Part::Tool(row) => Some(row),
                _ => None,
            })
            .collect()
    }

    fn edit_counts(transcript: &Transcript) -> Vec<Option<LineCounts>> {
        fn rows(parts: Vec<Part>, out: &mut Vec<Option<LineCounts>>) {
            for part in parts {
                match part {
                    Part::Tool(row) => out.push(row.counts),
                    Part::Run { rows, .. } => out.extend(rows.into_iter().map(|row| row.counts)),
                    Part::Worked { parts, .. } => rows(parts, out),
                    Part::Text { .. } | Part::Approval(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        for bubble in transcript.bubbles() {
            if let Bubble::Assistant(bubble) = bubble {
                rows(bubble.parts(), &mut out);
            }
        }
        out
    }

    #[test]
    fn a_finished_edit_is_diffed_once_while_its_call_and_output_stay_the_same() {
        let edit = |old: &str| Item {
            id: "fc_edit".into(),
            response_id: Some("resp_1".into()),
            created_at: Some(1.),
            seen: None,
            content: Content::Call {
                call_id: Some("call_edit".into()),
                name: "Edit".into(),
                arguments: Arc::new(serde_json::json!({
                    "file_path": "notes.md",
                    "old_string": old,
                    "new_string": "one\ntwo\nthree",
                })),
            },
        };
        let applied = |id: &str| Item {
            id: id.into(),
            response_id: Some("resp_1".into()),
            created_at: Some(2.),
            seen: None,
            content: Content::Output {
                call_id: Some("call_edit".into()),
                output: "Edit applied successfully.".into(),
            },
        };
        let mut session = transcript(
            vec![edit("one\nTWO"), applied("out_1")],
            SessionStatus::Idle,
        );
        let counted = LINE_DIFFS.with(Cell::get);
        let once = Some(LineCounts {
            additions: 2,
            removals: 1,
        });
        for _ in 0..3 {
            assert_eq!(edit_counts(&session), [once]);
        }
        assert_eq!(
            LINE_DIFFS.with(Cell::get) - counted,
            1,
            "one diff for three frames"
        );
        session.upsert(applied("out_1"));
        assert_eq!(edit_counts(&session), [once]);
        assert_eq!(
            LINE_DIFFS.with(Cell::get) - counted,
            2,
            "a new output is read again"
        );
        session.upsert(edit("one"));
        let twice = Some(LineCounts {
            additions: 2,
            removals: 0,
        });
        assert_eq!(edit_counts(&session), [twice]);
        assert_eq!(edit_counts(&session), [twice]);
        assert_eq!(
            LINE_DIFFS.with(Cell::get) - counted,
            3,
            "new arguments are read again"
        );
    }

    #[test]
    fn a_call_without_output_stops_counting_once_its_turn_ends() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("call_1")), &mut session, 1.);
        let running = tool_rows(&session, 3.5);
        assert_eq!(running[0].state, ToolState::Running);
        assert_eq!(running[0].duration, Some(2.5));
        assert!(session.has_running_call());
        live(
            SessionEvent::Status {
                status: SessionStatus::Idle,
                response_id: None,
                blocked_on: None,
            },
            &mut session,
            4.,
        );
        let parts_at = |clock: f64| match session.bubbles_at(clock).pop() {
            Some(Bubble::Assistant(bubble)) => bubble.parts(),
            other => panic!("{other:?}"),
        };
        assert_eq!(parts_at(100.), parts_at(1_000.), "nothing counts on");
        assert!(tool_rows(&session, 100.).is_empty(), "the run folds");
        assert!(!session.has_running_call());
        let mut stopped = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("call_1")), &mut stopped, 1.);
        live(live_call("fc_2", Some("call_2")), &mut stopped, 2.);
        live(live_call("fc_3", Some("call_3")), &mut stopped, 3.);
        live(live_call("fc_4", Some("call_4")), &mut stopped, 4.);
        live(
            SessionEvent::Status {
                status: SessionStatus::Idle,
                response_id: None,
                blocked_on: None,
            },
            &mut stopped,
            5.,
        );
        live(
            SessionEvent::Status {
                status: SessionStatus::Running,
                response_id: None,
                blocked_on: None,
            },
            &mut stopped,
            6.,
        );
        live(
            SessionEvent::TextDelta {
                delta: "Again.".into(),
                message_id: None,
                index: None,
            },
            &mut stopped,
            7.,
        );
        assert!(!stopped.has_running_call());
    }

    #[test]
    fn only_the_live_tail_counts_while_the_turn_goes_on() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("call_1")), &mut session, 1.);
        live(
            SessionEvent::TextDelta {
                delta: "Next.".into(),
                message_id: None,
                index: None,
            },
            &mut session,
            2.,
        );
        assert!(
            !session.has_running_call(),
            "an earlier call left without output does not keep the clock going"
        );
        live(live_call("fc_2", Some("call_2")), &mut session, 3.);
        assert!(session.has_running_call());
        live(live_output("fco_2", Some("call_2")), &mut session, 4.);
        assert!(!session.has_running_call());
        let done = tool_rows(&session, 50.);
        assert_eq!(done.last().map(|row| row.duration), Some(Some(1.)));
    }

    #[test]
    fn a_turn_whose_stream_ended_stays_unfolded_but_nothing_runs() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("call_1")), &mut session, 1.);
        session.stop_following();
        assert!(session.is_working(), "the last known status stays");
        assert!(!session.is_live());
        assert!(!session.has_running_call());
        let rows = tool_rows(&session, 50.);
        assert_eq!(rows.len(), 1, "the live tail keeps its row");
        assert_eq!(rows[0].state, ToolState::NoOutput);
        assert_eq!(rows[0].duration, None);
    }

    #[test]
    fn a_turn_whose_stream_failed_marks_its_unanswered_calls_failed() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("call_1")), &mut session, 1.);
        live(live_output("fco_1", Some("call_1")), &mut session, 2.);
        live(live_call("fc_2", Some("call_2")), &mut session, 3.);
        session.stream_failed();
        assert!(session.is_working(), "the last known status stays");
        assert!(!session.has_running_call());
        let rows = tool_rows(&session, 50.);
        let states: Vec<ToolState> = rows.iter().map(|row| row.state).collect();
        assert_eq!(states, [ToolState::Done, ToolState::Failed]);
        assert_eq!(rows[1].duration, None);
    }

    #[test]
    fn a_waiting_session_works_but_spins_only_its_live_call() {
        let mut session = transcript(Vec::new(), SessionStatus::Waiting);
        assert!(session.is_live(), "computeIsWorking: running or waiting");
        live(live_call("fc_1", Some("call_1")), &mut session, 1.);
        live(live_output("fco_1", Some("call_1")), &mut session, 2.);
        live(live_call("fc_2", Some("call_2")), &mut session, 3.);
        let rows = tool_rows(&session, 4.);
        let states: Vec<ToolState> = rows.iter().map(|row| row.state).collect();
        assert_eq!(states, [ToolState::Done, ToolState::Running]);
    }

    #[test]
    fn calls_without_a_call_id_stay_apart_and_their_outputs_mark_nothing_done() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", None), &mut session, 1.);
        live(live_call("fc_2", None), &mut session, 2.);
        live(live_output("fco_1", None), &mut session, 3.);
        let rows = tool_rows(&session, 4.);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(
            rows.iter().all(|row| row.state != ToolState::Done),
            "{rows:?}"
        );
        assert_ne!(rows[0].key, rows[1].key);
    }

    #[test]
    fn an_empty_call_id_is_an_id_that_pairs_a_call_with_its_output() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(live_call("fc_1", Some("")), &mut session, 1.);
        live(live_output("fco_1", Some("")), &mut session, 3.);
        let rows = tool_rows(&session, 4.);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].state, ToolState::Done);
        assert_eq!(rows[0].duration, Some(2.));
    }

    #[test]
    fn a_message_whose_content_is_a_string_shows_it() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(
            live_item(serde_json::json!({
                "id": "msg_u",
                "type": "message",
                "role": "user",
                "content": "Plain",
            })),
            &mut session,
            1.,
        );
        live(
            live_item(serde_json::json!({
                "id": "msg_a",
                "type": "message",
                "role": "assistant",
                "response_id": "r",
                "content": "Answer",
            })),
            &mut session,
            2.,
        );
        let bubbles = session.bubbles();
        assert_eq!(
            bubbles[0],
            Bubble::User {
                id: "msg_u".into(),
                text: "Plain".into(),
                attachments: Vec::new(),
                created_at: None,
            }
        );
        let Bubble::Assistant(answer) = &bubbles[1] else {
            panic!("{bubbles:?}")
        };
        assert_eq!(
            answer.parts(),
            [Part::Text {
                id: "msg_a".into(),
                text: "Answer".into()
            }]
        );
    }

    fn worked(transcript: &Transcript) -> Vec<Option<f64>> {
        parts(transcript)
            .into_iter()
            .filter_map(|part| match part {
                Part::Worked { seconds, .. } => Some(seconds),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_terminal_wait_the_stream_cleared_stays_cleared_until_the_list_row_changes() {
        let status = |blocked_on: Option<&str>| SessionEvent::Status {
            status: SessionStatus::Running,
            response_id: None,
            blocked_on: blocked_on.map(str::to_owned),
        };
        let prompt = || Some("permission prompt".to_owned());
        let mut old = transcript(Vec::new(), SessionStatus::Running);
        assert!(old.seed_blocked_on(prompt()));
        assert_eq!(old.blocked_on(), Some("permission prompt"));
        live(status(None), &mut old, 1.);
        assert_eq!(old.blocked_on(), None);
        assert!(!old.seed_blocked_on(prompt()), "the row has not changed");

        let mut reread = transcript(Vec::new(), SessionStatus::Running);
        reread.keep_terminal_wait(&old);
        assert!(!reread.seed_blocked_on(prompt()));
        assert_eq!(
            reread.blocked_on(),
            None,
            "the stream's status still stands"
        );
        assert!(!reread.seed_blocked_on(None));
        assert!(reread.seed_blocked_on(Some("dialog open".to_owned())));
        assert_eq!(reread.blocked_on(), Some("dialog open"), "a newer row");
        live(status(Some("terminal prompt")), &mut reread, 2.);
        assert_eq!(reread.blocked_on(), Some("terminal prompt"));
        assert!(!reread.seed_blocked_on(Some("dialog open".to_owned())));
        assert_eq!(reread.blocked_on(), Some("terminal prompt"));
    }

    #[test]
    fn a_turn_is_timed_on_one_clock_only() {
        let stored = transcript(
            vec![
                call("a", "r", "sys_os_shell", "ls", 1_000.),
                output("ao", "r", "a", 1_002.),
                text("t", "r", "Done.", 1_004.),
            ],
            SessionStatus::Idle,
        );
        assert_eq!(worked(&stored), [Some(4.)], "server stamps");

        let mut seen = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("r".into()), &mut seen, 0.);
        live(live_call("fc_1", Some("call_1")), &mut seen, 10.);
        live(live_output("fco_1", Some("call_1")), &mut seen, 11.);
        live(
            live_item(serde_json::json!({
                "id": "msg_a",
                "type": "message",
                "role": "assistant",
                "response_id": "r",
                "content": [{ "type": "output_text", "text": "Done." }],
            })),
            &mut seen,
            13.,
        );
        live(
            SessionEvent::Status {
                status: SessionStatus::Idle,
                response_id: None,
                blocked_on: None,
            },
            &mut seen,
            13.,
        );
        assert_eq!(worked(&seen), [Some(3.)], "page clock");

        let mut mixed = transcript(
            vec![call("a", "r", "sys_os_shell", "ls", 1_700_000_000.)],
            SessionStatus::Running,
        );
        live(SessionEvent::ResponseStarted("r".into()), &mut mixed, 0.);
        live(live_output("fco_a", Some("call_a")), &mut mixed, 5.);
        live(
            live_item(serde_json::json!({
                "id": "msg_a",
                "type": "message",
                "role": "assistant",
                "response_id": "r",
                "content": [{ "type": "output_text", "text": "Done." }],
            })),
            &mut mixed,
            6.,
        );
        live(
            SessionEvent::Status {
                status: SessionStatus::Idle,
                response_id: None,
                blocked_on: None,
            },
            &mut mixed,
            6.,
        );
        assert_eq!(
            worked(&mixed),
            [None],
            "a span across two clocks is not given"
        );
    }

    #[test]
    fn tool_names_read_as_the_official_titles() {
        assert_eq!(
            humanize("sys_scheduled_task_create"),
            "Create scheduled task"
        );
        assert_eq!(humanize("WebFetch"), "Web fetch");
        assert_eq!(
            ToolTitle::of(
                "sys_os_read",
                &serde_json::json!({ "path": "notes.md", "limit": "9" })
            ),
            ToolTitle::Named {
                verb: "Read".into(),
                body: "notes.md".into()
            }
        );
        assert_eq!(
            first_line("# set up\n\ncargo test \\\n --all"),
            "cargo test"
        );
    }

    fn status(status: SessionStatus, response: Option<&str>) -> SessionEvent {
        SessionEvent::Status {
            status,
            response_id: response.map(str::to_owned),
            blocked_on: None,
        }
    }

    fn live_text(id: &str, response: &str, text: &str) -> SessionEvent {
        live_item(serde_json::json!({
            "id": id,
            "type": "message",
            "role": "assistant",
            "response_id": response,
            "content": [{ "type": "output_text", "text": text }],
        }))
    }

    fn elicitation(id: &str, phase: &str) -> serde_json::Value {
        serde_json::json!({
            "type": "response.elicitation_request",
            "elicitation_id": id,
            "params": {
                "mode": "url",
                "message": "Agent wants to call sys_os_shell('ls'). Approve?",
                "requestedSchema": {},
                "phase": phase,
                "policy_name": "require_os_approval",
                "content_preview": "{\"command\": \"ls\"}",
            },
        })
    }

    fn asked(id: &str, phase: &str) -> SessionEvent {
        SessionEvent::ElicitationRequest(
            ElicitationRequest::from_event(&elicitation(id, phase)).expect("a request"),
        )
    }

    fn settled(id: &str, action: &str) -> SessionEvent {
        SessionEvent::ElicitationResolved(
            crate::server::elicitation::ElicitationResolution::from_event(
                &serde_json::json!({ "elicitation_id": id, "action": action }),
            )
            .expect("a resolution"),
        )
    }

    fn delta(text: &str) -> SessionEvent {
        SessionEvent::TextDelta {
            delta: text.into(),
            message_id: None,
            index: None,
        }
    }

    fn assistant_message(id: &str, text: &str) -> SessionEvent {
        live_item(serde_json::json!({
            "id": id,
            "type": "message",
            "role": "assistant",
            "response_id": "r",
            "content": [{ "type": "output_text", "text": text }],
        }))
    }

    /// Reads the rows of `transcript` as the page does, from `last`, and
    /// checks them against every row folded afresh.
    fn read_rows(transcript: &mut Transcript, last: &mut Bubbles, what: &str) {
        let rows = transcript.rows(100., last, usize::MAX);
        assert_eq!(
            rows.to_vec(),
            transcript.bubbles_at(100.),
            "the rows kept and read again, as all folded afresh, after {what}"
        );
        *last = rows;
    }

    fn consumed(id: &str, text: &str) -> SessionEvent {
        SessionEvent::InputConsumed {
            item_id: id.into(),
            kind: "message".into(),
            data: serde_json::json!({
                "role": "user",
                "content": [{ "type": "input_text", "text": text }],
            }),
        }
    }

    fn turn_item(kind: &str, id: &str, response: &str, call: &str) -> SessionEvent {
        live_item(match kind {
            "call" => serde_json::json!({
                "id": id, "type": "function_call", "response_id": response,
                "call_id": call, "name": "sys_os_shell", "arguments": "{\"command\": \"ls\"}",
            }),
            _ => serde_json::json!({
                "id": id, "type": "function_call_output", "response_id": response,
                "call_id": call, "output": "{}",
            }),
        })
    }

    #[test]
    fn rows_kept_from_the_last_reading_read_as_every_row_folded_afresh() {
        let mut items = Vec::new();
        for turn in 0..30 {
            let response = format!("old{turn}");
            items.push(user(&format!("u{turn}"), &format!("Question {turn}"), 1.));
            if turn % 3 == 0 {
                items.push(call(
                    &format!("c{turn}"),
                    &response,
                    "sys_os_shell",
                    "ls",
                    2.,
                ));
                items.push(output(
                    &format!("o{turn}"),
                    &response,
                    &format!("c{turn}"),
                    3.,
                ));
            }
            items.push(text(&format!("t{turn}"), &response, "Done.", 4.));
        }
        let mut session = transcript(items, SessionStatus::Idle);
        let mut last = Bubbles::default();
        read_rows(&mut session, &mut last, "opening");
        for turn in 0..4 {
            let response = format!("live{turn}");
            let events = vec![
                consumed(&format!("lu{turn}"), &format!("Live {turn}")),
                status(SessionStatus::Running, None),
                SessionEvent::ResponseStarted(response.clone()),
                delta("Looking"),
                delta(" around."),
                turn_item(
                    "call",
                    &format!("lc{turn}"),
                    &response,
                    &format!("call_l{turn}"),
                ),
                asked(&format!("ask{turn}"), "request"),
                settled(&format!("ask{turn}"), "accept"),
                turn_item(
                    "output",
                    &format!("lo{turn}"),
                    &response,
                    &format!("call_l{turn}"),
                ),
                live_text(&format!("lt{turn}"), &response, "Looking around."),
                delta("All"),
                live_text(&format!("lt{turn}b"), &response, "All"),
                SessionEvent::ResponseEnded(response.clone()),
                status(SessionStatus::Idle, Some(&response)),
            ];
            for (at, event) in events.into_iter().enumerate() {
                let what = format!("{event:?}");
                live(event, &mut session, 10. * turn as f64 + at as f64);
                read_rows(&mut session, &mut last, &what);
                if turn > 0 {
                    assert!(
                        last.settled_len() > 40,
                        "the history stays settled: {} after {what}",
                        last.settled_len()
                    );
                }
            }
        }
        // An item read again above the split, and the stream's end.
        session.upsert(text("t3", "old3", "Done again.", 4.));
        read_rows(&mut session, &mut last, "an older item changing");
        session.stream_failed();
        read_rows(&mut session, &mut last, "the stream failing");
    }

    fn marked(transcript: &Transcript) -> Vec<bool> {
        transcript
            .bubbles()
            .into_iter()
            .filter_map(|bubble| match bubble {
                Bubble::Assistant(assistant) => Some(assistant.is_interrupted()),
                _ => None,
            })
            .collect()
    }

    /// Each bubble, as the keys of what it shows: an assistant bubble's
    /// parts, an approval card standing alone in brackets.
    fn layout(transcript: &Transcript) -> Vec<Vec<String>> {
        transcript
            .bubbles()
            .into_iter()
            .map(|bubble| match bubble {
                Bubble::Assistant(bubble) => bubble
                    .parts()
                    .into_iter()
                    .map(|part| match part {
                        Part::Text { id, .. } => id,
                        Part::Tool(row) => row.key,
                        Part::Run { key, .. } | Part::Worked { key, .. } => key,
                        Part::Approval(card) => card.id().to_owned(),
                    })
                    .collect(),
                Bubble::Approval(card) => vec![format!("[{}]", card.id())],
                other => vec![other.key()],
            })
            .collect()
    }

    /// Every text the transcript shows, in order, a user message as `> text`.
    fn shown_texts(transcript: &Transcript) -> Vec<String> {
        transcript
            .bubbles()
            .into_iter()
            .flat_map(|bubble| match bubble {
                Bubble::Assistant(bubble) => bubble
                    .parts()
                    .into_iter()
                    .filter_map(|part| match part {
                        Part::Text { text, .. } => Some(text),
                        _ => None,
                    })
                    .collect(),
                Bubble::User { text, .. } => vec![format!("> {text}")],
                _ => Vec::new(),
            })
            .collect()
    }

    fn note(text: &str) -> Option<(NoteKind, String, bool)> {
        match system_note(text)? {
            SystemNote::Hidden => None,
            SystemNote::Shown {
                kind,
                label,
                has_body,
            } => Some((kind, label, has_body)),
        }
    }

    #[test]
    fn system_notes_read_as_the_official_labels() {
        assert_eq!(
            note("[System: interrupted]\nThe user interrupted."),
            Some((NoteKind::Interrupted, "Interrupted".into(), true))
        );
        assert_eq!(
            note("[Request interrupted by user for tool use]"),
            Some((NoteKind::Interrupted, "Interrupted".into(), false))
        );
        assert_eq!(note("[Request interrupted by user?]"), None);
        assert_eq!(
            note("[System: task t1 (sub_agent) completed]\nresult"),
            Some((
                NoteKind::TaskCompleted,
                "Sub-agent t1 completed".into(),
                true
            ))
        );
        assert_eq!(
            note("[System: task t2 (tool) cancelled]\nignored"),
            Some((NoteKind::TaskCancelled, "Tool t2 cancelled".into(), false))
        );
        assert_eq!(
            note("[System: background task b7 failed]"),
            Some((NoteKind::TaskFailed, "Background task failed".into(), false))
        );
        assert_eq!(
            note("[System: timer nightly fired]\nnote"),
            Some((NoteKind::TimerFired, "Timer nightly fired".into(), true))
        );
        assert_eq!(
            note("[System: terminal tui is idle]\nbody"),
            Some((NoteKind::TerminalIdle, "Terminal tui idle".into(), false))
        );
        assert_eq!(
            note("[System: something new]"),
            Some((NoteKind::Generic, "something new".into(), false))
        );
        assert!(matches!(
            system_note(
                "[System: sub-agent tests finished (completed) — 2 results waiting in inbox. Call sys_read_inbox to collect.]"
            ),
            Some(SystemNote::Hidden)
        ));
        assert!(matches!(
            system_note("[System: session resumed]"),
            Some(SystemNote::Hidden)
        ));
        assert_eq!(note("Hello"), None);
    }

    #[test]
    fn a_reply_streaming_around_a_sent_message_shows_once() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(delta("Here is "), &mut session, 2.);
        live(consumed("u", "Also check the tests"), &mut session, 3.);
        live(delta("what I found."), &mut session, 4.);
        live(
            live_text("m", "a", "Here is what I found."),
            &mut session,
            5.,
        );
        assert_eq!(
            shown_texts(&session),
            ["Here is what I found.", "> Also check the tests"]
        );
    }

    #[test]
    fn a_reply_finished_after_a_sent_message_with_no_more_deltas_shows_once() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(delta("Here is what I found."), &mut session, 2.);
        live(consumed("u", "Also check the tests"), &mut session, 3.);
        live(
            live_text("m", "a", "Here is what I found."),
            &mut session,
            4.,
        );
        assert_eq!(
            shown_texts(&session),
            ["Here is what I found.", "> Also check the tests"]
        );
    }

    #[test]
    fn an_interrupt_reaching_a_finished_turn_does_not_mark_its_reply() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(live_text("m", "a", "Done."), &mut session, 2.);
        live(SessionEvent::ResponseEnded("a".into()), &mut session, 3.);
        live(status(SessionStatus::Idle, None), &mut session, 3.);
        live(SessionEvent::Interrupted, &mut session, 4.);
        live(status(SessionStatus::Idle, None), &mut session, 4.);
        assert_eq!(marked(&session), [false]);
    }

    #[test]
    fn an_interrupt_reaching_a_running_turn_marks_it_once_the_session_is_idle() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(live_text("m", "a", "Part"), &mut session, 2.);
        live(SessionEvent::Interrupted, &mut session, 3.);
        live(status(SessionStatus::Idle, None), &mut session, 4.);
        assert_eq!(marked(&session), [true]);
    }

    #[test]
    fn an_idle_naming_a_turn_this_transcript_never_saw_settles_the_session() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(status(SessionStatus::Idle, Some("b")), &mut session, 2.);
        assert!(!session.is_working());
    }

    #[test]
    fn an_idle_naming_a_finished_older_turn_leaves_the_newer_one_running() {
        let mut session = transcript(Vec::new(), SessionStatus::Running);
        live(SessionEvent::ResponseStarted("a".into()), &mut session, 1.);
        live(SessionEvent::ResponseEnded("a".into()), &mut session, 2.);
        live(status(SessionStatus::Running, None), &mut session, 3.);
        live(SessionEvent::ResponseStarted("b".into()), &mut session, 3.);
        live(status(SessionStatus::Idle, Some("a")), &mut session, 4.);
        assert!(session.is_working());
        live(status(SessionStatus::Failed, Some("a")), &mut session, 4.);
        assert!(session.is_working());
        live(status(SessionStatus::Idle, Some("b")), &mut session, 5.);
        assert!(!session.is_working());
    }

    #[test]
    fn an_answered_approval_keeps_its_place_when_a_streamed_row_gives_way_to_its_message() {
        let mut session = transcript(vec![text("msg_1", "r", "Hi", 1.)], SessionStatus::Running);
        live(SessionEvent::ResponseStarted("r".into()), &mut session, 1.);
        live(delta("Hi"), &mut session, 2.);
        live(live_call("fc_c", Some("call_c")), &mut session, 3.);
        live(asked("elicit_1", "tool_call"), &mut session, 4.);
        live(settled("elicit_1", "accept"), &mut session, 5.);
        live(live_call("fc_d", Some("call_d")), &mut session, 6.);
        let before = layout(&session);
        assert_eq!(
            before,
            [vec![
                "msg_1",
                "live-text-1",
                "run-fc_c",
                "elicit_1",
                "call_d"
            ]]
        );
        live(assistant_message("msg_1", "Hi"), &mut session, 7.);
        assert_eq!(
            layout(&session),
            [vec!["msg_1", "run-fc_c", "elicit_1", "call_d"]]
        );
    }

    #[test]
    fn an_approval_from_the_snapshot_or_outside_a_turn_stands_alone_once_answered() {
        let mut session = Transcript::from_snapshot(SessionSnapshot {
            id: "s".into(),
            status: Some(SessionStatus::Running),
            items: vec![SnapshotItem {
                id: "msg_1".into(),
                kind: "message".into(),
                response_id: Some("r".into()),
                data: serde_json::json!({
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "Done." }],
                }),
                ..Default::default()
            }],
            pending_elicitations: vec![elicitation("elicit_s", "tool_call")],
            ..Default::default()
        });
        assert_eq!(
            layout(&session),
            [vec!["msg_1".to_owned()], vec!["[elicit_s]".to_owned()]]
        );
        live(settled("elicit_s", "accept"), &mut session, 2.);
        live(live_call("fc_c", Some("call_c")), &mut session, 3.);
        assert_eq!(
            layout(&session),
            [
                vec!["msg_1".to_owned()],
                vec!["[elicit_s]".to_owned()],
                vec!["call_c".to_owned()]
            ],
            "the snapshot's card came before the items read after it"
        );

        let mut fresh = transcript(Vec::new(), SessionStatus::Running);
        live(asked("elicit_r", "request"), &mut fresh, 1.);
        live(settled("elicit_r", "accept"), &mut fresh, 2.);
        live(SessionEvent::ResponseStarted("r".into()), &mut fresh, 3.);
        live(asked("elicit_t", "tool_call"), &mut fresh, 4.);
        live(settled("elicit_t", "decline"), &mut fresh, 5.);
        live(live_call("fc_c", Some("call_c")), &mut fresh, 6.);
        assert_eq!(
            layout(&fresh),
            [
                vec!["[elicit_r]".to_owned()],
                vec!["elicit_t".to_owned(), "call_c".to_owned()]
            ],
            "a request-phase card stands alone; a tool call's joins its turn"
        );
    }

    #[test]
    fn a_snapshot_read_again_keeps_the_viewers_verdicts_and_where_each_card_was() {
        let mut old = transcript(
            vec![Item {
                id: "msg_u".into(),
                response_id: Some("msg_u".into()),
                created_at: Some(0.),
                seen: None,
                content: Content::User("Go".into(), Vec::new()),
            }],
            SessionStatus::Running,
        );
        live(SessionEvent::ResponseStarted("r".into()), &mut old, 1.);
        live(delta("Checking."), &mut old, 2.);
        live(asked("elicit_1", "tool_call"), &mut old, 3.);
        live(asked("elicit_2", "tool_call"), &mut old, 4.);
        live(asked("elicit_3", "tool_call"), &mut old, 5.);
        assert!(old.approvals_mut().choose("elicit_1", Verdict::Accept));
        live(settled("elicit_3", "decline"), &mut old, 6.);
        let mut new = Transcript::from_snapshot(SessionSnapshot {
            id: "s".into(),
            status: Some(SessionStatus::Running),
            pending_elicitations: vec![elicitation("elicit_1", "tool_call")],
            ..Default::default()
        });
        new.upsert(Item {
            id: "msg_u".into(),
            response_id: Some("msg_u".into()),
            created_at: Some(0.),
            seen: None,
            content: Content::User("Go".into(), Vec::new()),
        });
        new.upsert(text("msg_a", "r", "Checking.", 2.));
        new.keep_approvals(&old);
        let status = |transcript: &Transcript, id: &str| {
            transcript
                .approvals
                .responded()
                .into_iter()
                .chain(transcript.approvals.pending())
                .find(|approval| approval.id() == id)
                .map(Approval::status)
        };
        assert_eq!(
            status(&new, "elicit_1"),
            Some(Status::Responded(Outcome::Verdict(Verdict::Accept))),
            "the verdict on its way stays, with no buttons to send another"
        );
        assert_eq!(
            status(&new, "elicit_2"),
            Some(Status::Responded(Outcome::Elsewhere)),
            "a card the snapshot no longer lists was settled elsewhere"
        );
        assert_eq!(
            status(&new, "elicit_3"),
            Some(Status::Responded(Outcome::Verdict(Verdict::Decline)))
        );
        assert!(new.approvals_mut().answered("elicit_1", true));
        assert_eq!(
            layout(&new),
            [
                vec!["msg_u".to_owned()],
                vec![
                    "msg_a".to_owned(),
                    "elicit_1".to_owned(),
                    "elicit_2".to_owned(),
                    "elicit_3".to_owned()
                ]
            ]
        );
    }

    /// The page applies what the stream sent while the snapshot was read on
    /// top of it, in order (`TranscriptPage::read`).
    fn read_with_queued(snapshot: SessionSnapshot, queued: Vec<SessionEvent>) -> Transcript {
        let mut transcript = Transcript::from_snapshot(snapshot);
        for (clock, event) in queued.into_iter().enumerate() {
            live(event, &mut transcript, clock as f64);
        }
        transcript
    }

    fn statuses(transcript: &Transcript) -> Vec<(String, Status)> {
        transcript
            .approvals
            .responded()
            .into_iter()
            .chain(transcript.approvals.pending())
            .map(|approval| (approval.id().to_owned(), approval.status()))
            .collect()
    }

    #[test]
    fn a_request_and_its_settlement_streamed_while_the_snapshot_loads_settle_one_card() {
        let snapshot = || SessionSnapshot {
            id: "s".into(),
            status: Some(SessionStatus::Running),
            ..Default::default()
        };
        let approved = vec![(
            "elicit_1".to_owned(),
            Status::Responded(Outcome::Verdict(Verdict::Accept)),
        )];
        let streamed = read_with_queued(
            snapshot(),
            vec![
                SessionEvent::ResponseStarted("r".into()),
                asked("elicit_1", "tool_call"),
                settled("elicit_1", "accept"),
                settled("elicit_1", ""),
            ],
        );
        assert_eq!(statuses(&streamed), approved);
        let listed = read_with_queued(
            SessionSnapshot {
                pending_elicitations: vec![elicitation("elicit_1", "tool_call")],
                ..snapshot()
            },
            vec![
                asked("elicit_1", "tool_call"),
                settled("elicit_1", "accept"),
            ],
        );
        assert_eq!(statuses(&listed), approved);
        let early = read_with_queued(snapshot(), vec![settled("elicit_1", "accept")]);
        assert!(
            statuses(&early).is_empty(),
            "a settlement before its card adds none"
        );
    }
}
