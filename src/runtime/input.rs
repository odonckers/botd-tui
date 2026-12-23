//! A terminal event can wait in the queue while a new approval replaces
//! the one the person saw. Keep the displayed target and connection with it.
use botd_client::Status;
use botd_client::domain::{DecisionId, RequestId, ThreadId};
use tokio::sync::{mpsc, watch};

use crate::model::{Data, Event, Focus, Model};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Prompt {
    thread: ThreadId,
    request: Option<RequestId>,
    decision: Option<DecisionId>,
    focus: Focus,
    covered: bool,
}

impl Prompt {
    fn displayed(model: &Model, data: &Data) -> Option<Self> {
        let thread = data.mirror(model)?.stream.thread()?;
        let request = crate::transcript::open_request(thread).map(botd_client::domain::Request::id);
        (request.is_some() || model.answering.is_some()).then_some(Self {
            thread: thread.id(),
            request,
            decision: model.answering,
            focus: model.focus,
            covered: model.overlay.is_some() || model.slash.is_some() || model.panes,
        })
    }
}

#[derive(Clone)]
pub(super) struct Frame {
    prompt: Option<Prompt>,
    status: watch::Receiver<Status>,
}

pub(super) struct Input {
    displayed: watch::Sender<Frame>,
    queued: mpsc::UnboundedReceiver<(Frame, Event)>,
}

impl Input {
    pub(super) fn start(status: &watch::Receiver<Status>) -> Self {
        let (displayed, frames) = watch::channel(Frame {
            prompt: None,
            status: status.clone(),
        });
        let (send, queued) = mpsc::unbounded_channel();
        super::read_input(send, frames);
        Self { displayed, queued }
    }

    pub(super) fn drawn(&self, model: &Model, data: &Data, status: &watch::Receiver<Status>) {
        self.displayed.send_replace(Frame {
            prompt: Prompt::displayed(model, data),
            status: status.clone(),
        });
    }

    pub(super) fn validate(
        &self,
        event: Event,
        changed: bool,
        model: &Model,
        data: &Data,
        notices: &crate::notify::Notices,
    ) -> Event {
        match &event {
            Event::Key(_) | Event::Mouse(_) | Event::Paste(_)
                if changed || self.displayed.borrow().prompt != Prompt::displayed(model, data) =>
            {
                Event::Changed
            }
            Event::Notified(notice) => {
                if changed || !data.receives_notices() {
                    return Event::Changed;
                }
                super::show(notices, notice);
                event
            }
            _ => event,
        }
    }

    pub(super) async fn next(&mut self) -> Option<Event> {
        let (captured, event) = self.queued.recv().await?;
        if matches!(event, Event::Key(_) | Event::Mouse(_) | Event::Paste(_))
            && (captured.status.has_changed().unwrap_or(true)
                || captured.prompt != self.displayed.borrow().prompt)
        {
            return Some(Event::Changed);
        }
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    #[tokio::test]
    async fn queued_keys_and_taps_cannot_answer_another_prompt_or_generation() {
        let (status, receiver) = watch::channel(Status::Connecting);
        let first = Prompt {
            thread: ThreadId::from_u128(1),
            request: Some(RequestId::from_u128(2)),
            decision: None,
            focus: Focus::Transcript,
            covered: false,
        };
        let original = Frame {
            prompt: Some(first),
            status: receiver,
        };
        let (displayed, _) = watch::channel(original.clone());
        let (send, queued) = mpsc::unbounded_channel();
        let mut input = Input { displayed, queued };
        let allow = Event::Key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        let tap = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        for replacement in [
            None,
            Some(Prompt {
                request: Some(RequestId::from_u128(3)),
                ..first
            }),
            Some(Prompt {
                thread: ThreadId::from_u128(4),
                ..first
            }),
            Some(Prompt {
                covered: true,
                ..first
            }),
        ] {
            for action in [allow.clone(), tap.clone()] {
                send.send((original.clone(), action)).unwrap();
                input.displayed.send_modify(|f| f.prompt = replacement);
                assert!(matches!(input.next().await, Some(Event::Changed)));
            }
        }
        input.displayed.send_replace(original.clone());
        send.send((original.clone(), allow.clone())).unwrap();
        assert!(matches!(input.next().await, Some(Event::Key(_))));
        send.send((original, allow)).unwrap();
        status.send_replace(Status::Connecting);
        assert!(matches!(input.next().await, Some(Event::Changed)));
    }
}
