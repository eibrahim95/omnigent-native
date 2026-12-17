use std::sync::mpsc;

use super::{Content, Verdict};
use crate::server::{RequestError, Unreachable};
use crate::sessions::{LoadError, SessionSource};

/// The verdicts on their way to the server, each sent on a thread of its
/// own and taken back by the page's stream poll, as the stream's events
/// are: GPUI's test scheduler takes a wake from a thread of its own making
/// for non-determinism.
#[derive(Default)]
pub struct Sends(Vec<(String, mpsc::Receiver<Result<(), LoadError>>)>);

impl Sends {
    /// Sends `verdict` for the elicitation `id` of the session `session`,
    /// with a question prompt's answers as `content`.
    pub fn send(
        &mut self,
        source: SessionSource,
        session: String,
        id: String,
        verdict: Verdict,
        content: Option<Content>,
    ) {
        let (sent, answer) = mpsc::channel();
        let elicitation = id.clone();
        std::thread::Builder::new()
            .name("approval-verdict".into())
            .spawn(move || {
                let result =
                    source.resolve_elicitation(&session, &elicitation, verdict, content.as_ref());
                sent.send(result).ok();
            })
            .ok();
        self.0.push((id, answer));
    }

    /// The verdicts answered since the last call, by elicitation id. One
    /// whose thread ended without an answer was not sent.
    pub fn answered(&mut self) -> Vec<(String, Result<(), LoadError>)> {
        let mut answered = Vec::new();
        self.0.retain(|(id, answer)| {
            let result = match answer.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => Err(LoadError::Request(
                    RequestError::Unreachable(Unreachable::Other("not sent".into())),
                )),
            };
            answered.push((id.clone(), result));
            false
        });
        answered
    }
}
