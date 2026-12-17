//! The transcript's rows, read again after each change at a cost bounded by
//! what changed, not by the history read (P12-3).
//!
//! The rows split where they settle: before a user message the stream can
//! no longer change, the rows stay as they were drawn, in segments shared
//! from one reading to the next; only the rows after it (the turn going on)
//! are folded again. A change the settled rows could show (an item above
//! the split, an approval, the stream's end) folds every row once more.

use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::SharedString;

use super::{Bubble, Content, Item, SystemNote, Transcript, identity, system_note};
use crate::transcript::approval::Approval;
use crate::transcript::work;

/// The transcript's items, in order, with the first place of each identity
/// ([`identity`]) to find an item again without reading them all, and the
/// first place changed since the rows were last read.
#[derive(Clone, Default)]
pub(super) struct Items {
    list: Vec<Item>,
    /// Built when first asked for after a change that moved items.
    places: Option<HashMap<(u8, String), usize>>,
    changed: usize,
}

impl Deref for Items {
    type Target = [Item];

    fn deref(&self) -> &[Item] {
        &self.list
    }
}

impl PartialEq for Items {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
    }
}

impl std::fmt::Debug for Items {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

impl Items {
    pub(super) fn push(&mut self, item: Item) {
        let at = self.list.len();
        if let Some(places) = &mut self.places {
            for key in identity(&item) {
                places.entry(key).or_insert(at);
            }
        }
        self.list.push(item);
        self.changed = self.changed.min(at);
    }

    /// Puts `item` in the place of the one at `at`.
    pub(super) fn set(&mut self, at: usize, item: Item) {
        if let Some(places) = &mut self.places {
            let now = identity(&item);
            for key in identity(&self.list[at]) {
                if !now.contains(&key) && places.get(&key) == Some(&at) {
                    places.remove(&key);
                }
            }
            for key in now {
                places.entry(key).or_insert(at);
            }
        }
        self.list[at] = item;
        self.changed = self.changed.min(at);
    }

    /// Changes the item at `at` in place, keeping what it is known by.
    pub(super) fn edit(&mut self, at: usize, edit: impl FnOnce(&mut Item)) {
        let item = &mut self.list[at];
        #[cfg(debug_assertions)]
        let known = identity(item);
        edit(item);
        #[cfg(debug_assertions)]
        debug_assert_eq!(known, identity(item), "an edit keeps the item's identity");
        self.changed = self.changed.min(at);
    }

    pub(super) fn remove(&mut self, at: usize) -> Item {
        self.places = None;
        self.changed = self.changed.min(at);
        self.list.remove(at)
    }

    pub(super) fn take(&mut self) -> Vec<Item> {
        self.places = None;
        self.changed = 0;
        std::mem::take(&mut self.list)
    }

    pub(super) fn replace(&mut self, list: Vec<Item>) {
        self.places = None;
        self.changed = 0;
        self.list = list;
    }

    /// The place of the first item `item` repeats ([`Item::repeats`]).
    pub(super) fn place_of(&mut self, item: &Item) -> Option<usize> {
        let places = self.places();
        identity(item)
            .iter()
            .filter_map(|key| places.get(key))
            .min()
            .copied()
    }

    /// The place of the item with the id `id`.
    pub(super) fn place_of_id(&mut self, id: &str) -> Option<usize> {
        self.places().get(&(0, id.to_owned())).copied()
    }

    fn places(&mut self) -> &HashMap<(u8, String), usize> {
        let list = &self.list;
        self.places.get_or_insert_with(|| {
            let mut places = HashMap::new();
            for (at, item) in list.iter().enumerate() {
                for key in identity(item) {
                    places.entry(key).or_insert(at);
                }
            }
            places
        })
    }

    /// The first place changed since the last call, if any; none changed
    /// from now on.
    fn take_changed(&mut self) -> usize {
        std::mem::replace(&mut self.changed, usize::MAX)
    }
}

/// A value with a revision that any change of it moves on, unique across
/// values, so rows built under one revision are known to hold.
#[derive(Clone, Default)]
pub(super) struct Tracked<T> {
    value: T,
    revision: u64,
}

static REVISIONS: AtomicU64 = AtomicU64::new(1);

impl<T> Tracked<T> {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }
}

impl<T> Deref for Tracked<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Tracked<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.revision = REVISIONS.fetch_add(1, Ordering::Relaxed);
        &mut self.value
    }
}

impl<T: PartialEq> PartialEq for Tracked<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Tracked<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(f)
    }
}

/// What the settled rows were folded under: a change of it folds them
/// again.
#[derive(Clone, Debug, Default, PartialEq)]
struct Basis {
    approvals: u64,
    followed: bool,
    agent_name: Option<String>,
}

/// Settled rows folded from one run of items.
#[derive(Debug)]
struct Segment {
    bubbles: Vec<Bubble>,
    keys: Vec<SharedString>,
    /// The place after its last item.
    items_end: usize,
    /// Its bubbles that are messages, not approval cards.
    messages: usize,
    /// The responses its items belong to.
    responses: HashSet<String>,
    /// What its calls are known by ([`Item::call_key`]).
    calls: HashSet<String>,
    /// The call ids of its outputs whose call is not settled.
    orphans: HashSet<String>,
}

/// The rows of one reading of the transcript, top to bottom: the settled
/// ones, in segments a later reading shares, then the others.
#[derive(Clone, Debug, Default)]
pub struct Bubbles {
    segments: Rc<Vec<Rc<Segment>>>,
    /// The first bubble of each segment, and the settled count last.
    starts: Rc<Vec<usize>>,
    tail: Vec<Bubble>,
    tail_messages: usize,
    basis: Basis,
}

impl Bubbles {
    pub fn len(&self) -> usize {
        self.settled_len() + self.tail.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many rows are settled, first.
    pub fn settled_len(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// How many settled rows are messages, not approval cards.
    pub fn settled_messages(&self) -> usize {
        self.segments.iter().map(|segment| segment.messages).sum()
    }

    /// How many rows are messages, not approval cards.
    pub fn messages(&self) -> usize {
        self.settled_messages() + self.tail_messages
    }

    pub fn get(&self, at: usize) -> Option<&Bubble> {
        let settled = self.settled_len();
        if at >= settled {
            return self.tail.get(at - settled);
        }
        let (segment, start) = self.segment_of(at);
        segment.bubbles.get(at - start)
    }

    /// The key of the settled row `at`.
    pub fn settled_key(&self, at: usize) -> SharedString {
        let (segment, start) = self.segment_of(at);
        segment.keys[at - start].clone()
    }

    fn segment_of(&self, at: usize) -> (&Segment, usize) {
        let index = self.starts.partition_point(|start| *start <= at) - 1;
        (&self.segments[index], self.starts[index])
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Bubble> {
        self.segments
            .iter()
            .flat_map(|segment| segment.bubbles.iter())
            .chain(self.tail.iter())
    }

    /// How many settled segments, from the first, `other` shares with
    /// these rows, folded under the same basis.
    pub fn shared_segments(&self, other: &Bubbles) -> usize {
        if self.basis != other.basis {
            return 0;
        }
        self.segments
            .iter()
            .zip(other.segments.iter())
            .take_while(|(a, b)| Rc::ptr_eq(a, b))
            .count()
    }

    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// The last row that is a message, not an approval card, and its place.
    pub fn last_message(&self) -> Option<(usize, &Bubble)> {
        let len = self.len();
        self.iter()
            .rev()
            .enumerate()
            .find(|(_, bubble)| !matches!(bubble, Bubble::Approval(_)))
            .map(|(back, bubble)| (len - 1 - back, bubble))
    }

    /// Every row, in order, as one list.
    pub fn to_vec(&self) -> Vec<Bubble> {
        self.iter().cloned().collect()
    }

    fn items_end(&self) -> usize {
        self.segments.last().map_or(0, |segment| segment.items_end)
    }
}

/// Bubbles folded from a run of items, and for each the place of the item
/// that made it, for a user message or a system note.
struct Folded {
    bubbles: Vec<Bubble>,
    made_by: Vec<Option<usize>>,
}

impl Transcript {
    /// The rows now, given `last`, the rows of the last reading: its
    /// settled segments are kept while nothing they show changed, and the
    /// rows after them folded again. Settles at most `limit` messages, so a
    /// send failure placed after that many stays among the rows read again.
    pub fn rows(&mut self, clock: f64, last: &Bubbles, limit: usize) -> Bubbles {
        let changed = self.items.take_changed();
        let touched = std::mem::take(&mut self.calls_touched);
        let kept = !last.segments.is_empty()
            && last.basis == self.basis()
            && changed >= last.items_end()
            && self.items.len() >= last.items_end()
            && last.settled_messages() <= limit
            && touched
                .iter()
                .all(|key| last.segments.iter().all(|s| !s.calls.contains(key)))
            && self.response.as_ref().is_none_or(|response| {
                last.segments
                    .iter()
                    .all(|segment| !segment.responses.contains(response))
            });
        kept.then(|| self.rows_after(clock, last, limit))
            .flatten()
            .unwrap_or_else(|| self.rows_from_top(clock, limit))
    }

    /// Every row, folded from the first item, with the settled ones split
    /// off as one segment.
    pub(super) fn rows_from_top(&self, clock: f64, limit: usize) -> Bubbles {
        let Folded {
            mut bubbles,
            made_by,
        } = self.fold(0, clock);
        let outputs = self.outputs_by_call(0);
        self.finish_bubbles(&mut bubbles, &outputs, clock);
        let basis = self.basis();
        let mut rows = Bubbles {
            basis,
            ..Bubbles::default()
        };
        let (count, end) = self.settle_point(&bubbles, &made_by, 0, limit);
        let tail = bubbles.split_off(count);
        if count > 0 {
            let segment = self.segment(bubbles, 0, end, &[]);
            rows.segments = Rc::new(vec![Rc::new(segment)]);
            rows.starts = Rc::new(vec![0, count]);
        }
        rows.tail_messages = messages(&tail);
        rows.tail = tail;
        rows
    }

    /// The rows after `last`'s settled ones, folded again, `last`'s kept;
    /// none when a row it settled would show otherwise now.
    fn rows_after(&self, clock: f64, last: &Bubbles, limit: usize) -> Option<Bubbles> {
        let start = last.items_end();
        let settled_call = |call: &str| last.segments.iter().any(|s| s.calls.contains(call));
        let orphaned = |call: &str| last.segments.iter().any(|s| s.orphans.contains(call));
        for item in &self.items[start..] {
            match &item.content {
                // An output of a settled call would change its row.
                Content::Output {
                    call_id: Some(call),
                    ..
                } if settled_call(call) => return None,
                // A settled output of this call would be missed.
                Content::Call {
                    call_id: Some(call),
                    ..
                } if orphaned(call) => return None,
                _ => {}
            }
        }
        let Folded {
            mut bubbles,
            made_by,
        } = self.fold(start, clock);
        let outputs = self.outputs_by_call(start);
        self.finish_bubbles(&mut bubbles, &outputs, clock);
        let settled = last.settled_messages();
        let (count, end) =
            self.settle_point(&bubbles, &made_by, start, limit.saturating_sub(settled));
        let tail = bubbles.split_off(count);
        let mut rows = Bubbles {
            segments: last.segments.clone(),
            starts: last.starts.clone(),
            tail_messages: messages(&tail),
            tail,
            basis: last.basis.clone(),
        };
        if count > 0 {
            let segment = self.segment(bubbles, start, end, &last.segments);
            let mut segments = (*last.segments).clone();
            segments.push(Rc::new(segment));
            let mut starts = (*last.starts).clone();
            starts.push(last.settled_len() + count);
            rows.segments = Rc::new(segments);
            rows.starts = Rc::new(starts);
        }
        Some(rows)
    }

    fn basis(&self) -> Basis {
        Basis {
            approvals: self.approvals.revision(),
            followed: self.followed,
            agent_name: self.agent_name.clone(),
        }
    }

    /// The settled segment of `bubbles`, folded from the items from
    /// `start` to `end`, after `before`.
    fn segment(
        &self,
        bubbles: Vec<Bubble>,
        start: usize,
        end: usize,
        before: &[Rc<Segment>],
    ) -> Segment {
        let items = &self.items[start..end];
        let calls: HashSet<String> = items
            .iter()
            .filter(|item| matches!(item.content, Content::Call { .. }))
            .map(|item| item.call_key().to_owned())
            .collect();
        let orphans = items
            .iter()
            .filter_map(Item::output_of)
            .filter(|call| {
                !calls.contains(*call) && before.iter().all(|s| !s.calls.contains(*call))
            })
            .map(str::to_owned)
            .collect();
        Segment {
            keys: bubbles
                .iter()
                .map(|bubble| SharedString::from(bubble.key()))
                .collect(),
            messages: messages(&bubbles),
            bubbles,
            items_end: end,
            responses: items
                .iter()
                .filter_map(|item| item.response_id.clone())
                .collect(),
            calls,
            orphans,
        }
    }

    /// Where the bubbles folded from `start` may settle: the most of them
    /// (and the place after their items) that end with a user message or
    /// a system note and hold at most `limit` messages, no item of the
    /// response the stream reports on, and no call whose output is not
    /// among them, nor an output whose call is not.
    fn settle_point(
        &self,
        bubbles: &[Bubble],
        made_by: &[Option<usize>],
        start: usize,
        limit: usize,
    ) -> (usize, usize) {
        let items = &self.items[start..];
        let current = self
            .response
            .as_ref()
            .and_then(|response| {
                items
                    .iter()
                    .position(|item| item.response_id.as_ref() == Some(response))
            })
            .map_or(usize::MAX, |at| start + at);
        // A call and its output keep together: no split between them.
        let mut calls: HashMap<&str, usize> = HashMap::new();
        for (at, item) in items.iter().enumerate() {
            if let Some(call) = item.call_id() {
                calls.entry(call).or_insert(at);
            }
        }
        let mut spans = vec![0i32; items.len() + 2];
        for (at, item) in items.iter().enumerate() {
            if let Some(call) = item.output_of().and_then(|call| calls.get(call)) {
                let (low, high) = (at.min(*call), at.max(*call));
                spans[low + 1] += 1;
                spans[high + 1] -= 1;
            }
        }
        let mut open = 0;
        let split: Vec<bool> = spans
            .iter()
            .map(|change| {
                open += change;
                open == 0
            })
            .collect();
        let mut messages = 0;
        let mut best = (0, start);
        for (index, bubble) in bubbles.iter().enumerate() {
            if !matches!(bubble, Bubble::Approval(_)) {
                messages += 1;
            }
            let Some(made) = made_by[index] else {
                continue;
            };
            let end = made + 1;
            if messages <= limit && end <= current && split[end - start] {
                best = (index + 1, end);
            }
        }
        best
    }

    /// The outputs of the items from `start`, by their call id, in order.
    fn outputs_by_call(&self, start: usize) -> HashMap<&str, Vec<&Item>> {
        let mut outputs: HashMap<&str, Vec<&Item>> = HashMap::new();
        for item in &self.items[start..] {
            if let Some(call) = item.output_of() {
                outputs.entry(call).or_default().push(item);
            }
        }
        outputs
    }

    /// Folds the items from `start`, where no turn is open, into bubbles,
    /// as the official transcript groups them: an answered approval goes
    /// back into the turn it arrived in, or stands alone where it arrived
    /// when it has no turn; pending ones come last
    /// (`stripPendingElicitations`, `chatBubbleParts.tsx:576-618`).
    fn fold(&self, start: usize, clock: f64) -> Folded {
        let mut answered = self
            .approvals
            .responded()
            .into_iter()
            .filter(|approval| approval.at() >= start)
            .peekable();
        let mut folded = Folded {
            bubbles: Vec::new(),
            made_by: Vec::new(),
        };
        let mut turn: Vec<&Item> = Vec::new();
        let mut cards: Vec<(usize, Approval)> = Vec::new();
        let mut between: Vec<&Approval> = Vec::new();
        let flush =
            |turn: &mut Vec<&Item>, cards: &mut Vec<(usize, Approval)>, folded: &mut Folded| {
                if !turn.is_empty() {
                    folded
                        .bubbles
                        .push(Bubble::Assistant(super::AssistantBubble {
                            items: std::mem::take(turn).into_iter().cloned().collect(),
                            approvals: std::mem::take(cards),
                            outputs: Vec::new(),
                            calls: HashMap::new(),
                            clock,
                            live: false,
                            followed: self.followed,
                            failed: false,
                            interrupted: false,
                            counts: self.counts.clone(),
                        }));
                    folded.made_by.push(None);
                }
            };
        let standalone = |between: &mut Vec<&Approval>, folded: &mut Folded| {
            for approval in between.drain(..) {
                folded.bubbles.push(Bubble::Approval(approval.clone()));
                folded.made_by.push(None);
            }
        };
        for index in start..=self.items.len() {
            while let Some(approval) = answered.next_if(|approval| approval.at() <= index) {
                if approval.stands_alone() {
                    flush(&mut turn, &mut cards, &mut folded);
                    standalone(&mut between, &mut folded);
                    folded.bubbles.push(Bubble::Approval(approval.clone()));
                    folded.made_by.push(None);
                } else if turn.is_empty() {
                    between.push(approval);
                } else {
                    cards.push((turn.len(), approval.clone()));
                }
            }
            let Some(item) = self.items.get(index) else {
                break;
            };
            if item.response_id.is_none() {
                continue;
            }
            match &item.content {
                Content::User(text, attachments) => {
                    flush(&mut turn, &mut cards, &mut folded);
                    standalone(&mut between, &mut folded);
                    let note = attachments.is_empty().then(|| system_note(text)).flatten();
                    match note {
                        Some(SystemNote::Hidden) => {}
                        Some(SystemNote::Shown {
                            kind,
                            label,
                            has_body,
                        }) => {
                            folded.bubbles.push(Bubble::System {
                                id: item.id.clone(),
                                kind,
                                label,
                                has_body,
                            });
                            folded.made_by.push(Some(index));
                        }
                        None => {
                            folded.bubbles.push(Bubble::User {
                                id: item.id.clone(),
                                text: text.clone(),
                                attachments: attachments.clone(),
                                created_at: item.created_at,
                            });
                            folded.made_by.push(Some(index));
                        }
                    }
                }
                Content::Assistant(_) | Content::Call { .. } => {
                    if turn
                        .last()
                        .is_some_and(|last| last.response_id != item.response_id)
                    {
                        flush(&mut turn, &mut cards, &mut folded);
                    }
                    if turn.is_empty() {
                        cards.extend(between.drain(..).map(|approval| (0, approval.clone())));
                    }
                    turn.push(item);
                }
                Content::Error(failure) => {
                    flush(&mut turn, &mut cards, &mut folded);
                    standalone(&mut between, &mut folded);
                    folded.bubbles.push(Bubble::Error {
                        id: item.id.clone(),
                        notice: super::ErrorNotice::of(failure, self.agent_name.as_deref()),
                    });
                    folded.made_by.push(None);
                }
                Content::Output { .. } | Content::Other => {}
            }
        }
        flush(&mut turn, &mut cards, &mut folded);
        standalone(&mut between, &mut folded);
        for approval in self.approvals.pending() {
            folded.bubbles.push(Bubble::Approval(approval.clone()));
            folded.made_by.push(None);
        }
        work::add(|work| work.bubbles_built += folded.bubbles.len());
        folded
    }

    /// Gives each turn of `bubbles` its calls' outputs and times, and marks
    /// the live one and the interrupted one.
    fn finish_bubbles(
        &self,
        bubbles: &mut [Bubble],
        outputs: &HashMap<&str, Vec<&Item>>,
        clock: f64,
    ) {
        let last = bubbles
            .iter()
            .rposition(|bubble| !matches!(bubble, Bubble::Approval(_)))
            .unwrap_or_default();
        let live = self.is_working();
        for (index, bubble) in bubbles.iter_mut().enumerate() {
            if let Bubble::Assistant(assistant) = bubble {
                let mut own: Vec<&Item> = Vec::new();
                for item in &assistant.items {
                    if let Some(call) = item.call_id() {
                        own.extend(outputs.get(call).into_iter().flatten());
                    }
                    if matches!(item.content, Content::Call { .. })
                        && let Some(time) = self.calls.get(item.call_key())
                    {
                        assistant.calls.insert(item.call_key().to_owned(), *time);
                    }
                }
                own.sort_by_key(|item| *item as *const Item);
                own.dedup_by_key(|item| *item as *const Item);
                assistant.outputs = own.into_iter().cloned().collect();
                assistant.clock = clock;
                let response = assistant.response().map(str::to_owned);
                assistant.live = live
                    && index == last
                    && response
                        .as_ref()
                        .is_none_or(|response| !self.stopped.contains(response))
                    && self.response.as_ref().is_none_or(|response| {
                        assistant
                            .items
                            .iter()
                            .any(|item| item.response_id.as_ref() == Some(response))
                    });
                assistant.interrupted = !assistant.live
                    && response.is_some()
                    && response == self.response
                    && response
                        .as_ref()
                        .is_some_and(|response| self.interrupted.contains(response));
                assistant.failed = assistant.live && self.failed;
            }
        }
        let mut marked: Vec<String> = Vec::new();
        for bubble in bubbles.iter_mut().rev() {
            if let Bubble::Assistant(assistant) = bubble
                && assistant.interrupted
                && let Some(response) = assistant.response().map(str::to_owned)
            {
                if marked.contains(&response) {
                    assistant.interrupted = false;
                } else {
                    marked.push(response);
                }
            }
        }
    }
}

fn messages(bubbles: &[Bubble]) -> usize {
    bubbles
        .iter()
        .filter(|bubble| !matches!(bubble, Bubble::Approval(_)))
        .count()
}
