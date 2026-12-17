//! Follow-ups held until the session is free: the official queued strip's
//! rules (`shouldQueueSend`, `lib/messageQueue.ts:13-29`;
//! `maybeFlushQueuedHead` and `queuedSendOptions`,
//! `chatStore.ts:2775-2805`, `:4733-4766`), apart from any view.

use super::attachments::Attachment;
use super::model::Attempt;

/// Whether a submission waits in the queue rather than going out now. Send
/// steers a busy agent (Always steer, on by default,
/// `alwaysSteerPreferences.ts:16`), so only Ctrl+Enter (`queue`) holds one
/// back while a turn runs; anything already queued keeps later messages
/// behind it.
pub fn should_queue(queue: bool, running: bool, has_queued: bool) -> bool {
    has_queued || (queue && running)
}

/// One follow-up waiting in the strip.
#[derive(Clone, Debug)]
pub struct Queued {
    pub id: u64,
    pub attempt: Attempt,
    pub files: Vec<Attachment>,
    /// On its way to the server.
    pub sending: bool,
    /// Its last send failed: it waits for Retry, and holds back those after it.
    pub failed: bool,
}

/// The session's queue, head first: the order they go out.
#[derive(Debug, Default)]
pub struct Queue {
    items: Vec<Queued>,
    next: u64,
}

impl Queue {
    pub fn items(&self) -> &[Queued] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn push(&mut self, attempt: Attempt, files: Vec<Attachment>) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push(Queued {
            id,
            attempt,
            files,
            sending: false,
            failed: false,
        });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Queued> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Whether one of them is on its way to the server.
    pub fn is_sending(&self) -> bool {
        self.items.iter().any(|item| item.sending)
    }

    /// The one the session takes next when it is free: the head, unless it
    /// failed (it waits for Retry) or is already on its way
    /// (`sendableQueuedHead`, `chatStore.ts:4662-4668`).
    pub fn ready_head(&self) -> Option<u64> {
        let head = self.items.first()?;
        (!head.failed && !self.is_sending()).then_some(head.id)
    }

    /// Marks `id` as on its way and hands back what to send. Nothing while
    /// another is on its way, so none goes out twice or out of turn.
    pub fn start(&mut self, id: u64) -> Option<Attempt> {
        if self.is_sending() {
            return None;
        }
        let item = self.items.iter_mut().find(|item| item.id == id)?;
        item.sending = true;
        item.failed = false;
        Some(item.attempt.clone())
    }

    /// The server took `id`: it leaves the queue.
    pub fn accepted(&mut self, id: u64) -> Option<Queued> {
        let at = self.items.iter().position(|item| item.id == id)?;
        Some(self.items.remove(at))
    }

    /// The send of `id` failed: it stays, whole, under the same message id,
    /// until the viewer retries, edits or removes it.
    pub fn failed(&mut self, id: u64) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.sending = false;
            item.failed = true;
        }
    }

    /// Takes `id` out of the queue, unless it is on its way.
    pub fn remove(&mut self, id: u64) -> Option<Queued> {
        let at = self
            .items
            .iter()
            .position(|item| item.id == id && !item.sending)?;
        Some(self.items.remove(at))
    }

    pub fn file(&self, key: u64) -> Option<&Attachment> {
        self.items
            .iter()
            .flat_map(|item| &item.files)
            .find(|file| file.key == key)
    }

    pub fn file_mut(&mut self, key: u64) -> Option<&mut Attachment> {
        self.items
            .iter_mut()
            .flat_map(|item| &mut item.files)
            .find(|file| file.key == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(text: &str) -> Attempt {
        Attempt {
            text: text.into(),
            attachments: Vec::new(),
            stable_id: format!("id-{text}"),
        }
    }

    #[test]
    fn send_steers_a_running_turn_and_ctrl_enter_queues() {
        assert!(!should_queue(false, true, false));
        assert!(should_queue(true, true, false));
        assert!(!should_queue(true, false, false));
        assert!(should_queue(false, false, true));
    }

    #[test]
    fn the_head_goes_out_once_and_in_order() {
        let mut queue = Queue::default();
        let first = queue.push(attempt("a"), Vec::new());
        let second = queue.push(attempt("b"), Vec::new());
        assert_eq!(queue.ready_head(), Some(first));
        assert_eq!(queue.start(first).unwrap().text, "a");
        assert_eq!(queue.ready_head(), None);
        assert!(queue.start(second).is_none());
        queue.accepted(first);
        assert_eq!(queue.ready_head(), Some(second));
    }

    #[test]
    fn a_failed_head_waits_for_retry_with_its_id() {
        let mut queue = Queue::default();
        let first = queue.push(attempt("a"), Vec::new());
        queue.push(attempt("b"), Vec::new());
        queue.start(first);
        queue.failed(first);
        assert_eq!(queue.ready_head(), None);
        assert_eq!(queue.start(first).unwrap().stable_id, "id-a");
    }

    #[test]
    fn one_on_its_way_cannot_be_removed() {
        let mut queue = Queue::default();
        let first = queue.push(attempt("a"), Vec::new());
        queue.start(first);
        assert!(queue.remove(first).is_none());
    }
}
