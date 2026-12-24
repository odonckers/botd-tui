//! A terminal event can wait in the queue while a new approval replaces
//! the one the person saw. Keep the displayed target and connection with it.
use botd_client::Status;
use botd_client::domain::{DecisionId, RequestId, ThreadId};
use ratatui::crossterm::event::{KeyEventKind, MouseButton, MouseEventKind};
use tokio::sync::{mpsc, watch};

use crate::model::{Data, Event, Focus, Model};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Prompt {
    thread: ThreadId,
    request: Option<RequestId>,
    decision: Option<DecisionId>,
    focus: Focus,
    covered: bool,
    approval: Option<ApprovalFrame>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ApprovalFrame {
    fingerprint: [u8; 32],
    choice: Option<bool>,
    size: (u16, u16),
    pending: bool,
}

impl Prompt {
    fn displayed(model: &Model, data: &Data) -> Option<Self> {
        // A queued Enter or tap must not confirm a choice the terminal
        // hasn't displayed yet. The shell can arrive before the thread.
        if let Some(crate::Overlay::Approval {
            thread,
            decision,
            fingerprint,
            choice,
            ..
        }) = model.overlay
        {
            return Some(Self {
                thread,
                request: None,
                decision: Some(decision),
                focus: model.focus,
                covered: model.panes,
                approval: Some(ApprovalFrame {
                    fingerprint,
                    choice,
                    size: model.size,
                    pending: model.decisions.contains_key(&(thread, decision)),
                }),
            });
        }
        let thread = data.mirror(model)?.stream.thread()?;
        let request = crate::transcript::open_request(thread).map(botd_client::domain::Request::id);
        (request.is_some() || model.answering.is_some()).then_some(Self {
            thread: thread.id(),
            request,
            decision: model.answering,
            approval: None,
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

// Never replay stale input. Leave an earlier failure visible and don't
// interrupt the user for pointer motion or key releases.
fn ignored(event: &Event, model: &Model) -> Event {
    let action = match event {
        Event::Key(key) => key.kind != KeyEventKind::Release,
        Event::Mouse(mouse) => mouse.kind == MouseEventKind::Down(MouseButton::Left),
        Event::Paste(_) => true,
        _ => false,
    };
    if action && model.notice.is_none() {
        Event::Failed("Input ignored · check the current session".into())
    } else {
        Event::Changed
    }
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
                ignored(&event, model)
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

    pub(super) async fn next(&mut self, model: &Model) -> Option<Event> {
        let (captured, event) = self.queued.recv().await?;
        if matches!(event, Event::Key(_) | Event::Mouse(_) | Event::Paste(_))
            && (captured.status.has_changed().unwrap_or(true)
                || captured.prompt != self.displayed.borrow().prompt)
        {
            return Some(ignored(&event, model));
        }
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};

    #[tokio::test]
    async fn queued_enter_cannot_confirm_a_selection_before_it_was_drawn() {
        let (_status, receiver) = watch::channel(Status::Connecting);
        let model = Model::new(String::new(), (40, 24));
        let approval = ApprovalFrame {
            fingerprint: [7; 32],
            choice: None,
            size: model.size,
            pending: false,
        };
        let prompt = Prompt {
            thread: ThreadId::from_u128(1),
            request: None,
            decision: Some(DecisionId::from_u128(2)),
            focus: Focus::Transcript,
            covered: false,
            approval: Some(approval),
        };
        let original = Frame {
            prompt: Some(prompt),
            status: receiver,
        };
        let (displayed, _) = watch::channel(original.clone());
        let (send, queued) = mpsc::unbounded_channel();
        let mut input = Input { displayed, queued };
        let enter = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        send.send((original, enter.clone())).unwrap();
        input.displayed.send_modify(|f| {
            f.prompt = Some(Prompt {
                approval: Some(ApprovalFrame {
                    choice: Some(true),
                    ..approval
                }),
                ..prompt
            });
        });
        assert!(matches!(input.next(&model).await, Some(Event::Failed(_))));
        send.send((input.displayed.borrow().clone(), enter))
            .unwrap();
        assert!(matches!(input.next(&model).await, Some(Event::Key(_))));
    }

    #[tokio::test]
    async fn queued_keys_and_taps_cannot_answer_another_prompt_or_generation() {
        let (status, receiver) = watch::channel(Status::Connecting);
        let mut model = Model::new(String::new(), (80, 24));
        let first = Prompt {
            thread: ThreadId::from_u128(1),
            request: Some(RequestId::from_u128(2)),
            decision: None,
            approval: None,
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
            for action in [allow.clone(), tap.clone(), Event::Paste("private".into())] {
                send.send((original.clone(), action)).unwrap();
                input.displayed.send_modify(|f| f.prompt = replacement);
                assert!(
                    matches!(input.next(&model).await, Some(Event::Failed(message)) if message == "Input ignored · check the current session")
                );
            }
        }
        input.displayed.send_replace(original.clone());
        // The prompt became visible while the previous frame was current.
        let earlier = Frame {
            prompt: None,
            ..original.clone()
        };
        send.send((earlier.clone(), allow.clone())).unwrap();
        assert!(matches!(input.next(&model).await, Some(Event::Failed(_))));
        let motion = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 2,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        model.notice = Some("Send unconfirmed".into());
        send.send((earlier.clone(), allow.clone())).unwrap();
        assert!(matches!(input.next(&model).await, Some(Event::Changed)));
        model.notice = None;
        send.send((earlier, motion)).unwrap();
        assert!(matches!(input.next(&model).await, Some(Event::Changed)));
        send.send((original.clone(), allow.clone())).unwrap();
        assert!(matches!(input.next(&model).await, Some(Event::Key(_))));
        send.send((original, allow)).unwrap();
        status.send_replace(Status::Connecting);
        assert!(
            matches!(input.next(&model).await, Some(Event::Failed(message)) if message == "Input ignored · check the current session")
        );
    }
}
