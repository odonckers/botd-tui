//! Held steps are agent decisions, separate from harness requests.
//! Bind a choice to the exact live question and its originating connection.
use crate::{
    Action, Command, Data, Effect, Model, Overlay, model::Submission, review, theme, view,
};
use botd_client::{
    domain::{APPROVE, DENY, DecisionAnswer, GatedTool},
    protocol::AgentDecision,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::Span,
    widgets::{Clear, Paragraph},
};
use sha2::{Digest as _, Sha256};

fn fingerprint(item: &AgentDecision) -> Option<[u8; 32]> {
    Some(Sha256::digest(serde_json::to_vec(item).ok()?).into())
}

pub fn open(model: &mut Model, data: &Data, item: &AgentDecision) {
    if let Some(fingerprint) = fingerprint(item) {
        model.overlay = Some(Overlay::Approval {
            thread: item.thread,
            decision: item.decision,
            status: data.status.clone(),
            fingerprint,
            scroll: 0,
            choice: None,
        });
    }
}

fn current<'a>(model: &Model, data: &Data<'a>) -> Option<&'a AgentDecision> {
    let Overlay::Approval {
        thread,
        decision,
        status,
        fingerprint: pin,
        ..
    } = model.overlay.as_ref()?
    else {
        return None;
    };
    if status != data.status || model.thread() != Some(*thread) {
        return None;
    }
    data.live_shell()?.agent_decisions.iter().find(|d| {
        d.thread == *thread
            && d.decision == *decision
            && d.kind.gate().is_some()
            && fingerprint(d).as_ref() == Some(pin)
    })
}

pub fn resize(model: &mut Model, size: (u16, u16)) {
    if size != model.size
        && let Some(Overlay::Approval { choice, scroll, .. }) = &mut model.overlay
    {
        *choice = None;
        *scroll = 0;
    }
}

pub fn settle(model: &mut Model, data: &Data) {
    if matches!(model.overlay, Some(Overlay::Approval { .. })) && current(model, data).is_none() {
        model.overlay = None;
    }
    if !model.decisions.is_empty()
        && let Some(shell) = data.live_shell()
    {
        model.decisions.retain(|&(thread, decision), _| {
            shell
                .agent_decisions
                .iter()
                .any(|d| d.thread == thread && d.decision == decision)
        });
    }
}

fn allowed(model: &Model, data: &Data, item: &AgentDecision) -> bool {
    model.size.0 >= 32
        && model.size.1 >= 8
        && crate::contacts::operator(data.status)
        && !model.decisions.contains_key(&(item.thread, item.decision))
        && item.options == [APPROVE, DENY]
        && item
            .kind
            .gate()
            .is_some_and(|g| g.tool != GatedTool::Unknown)
}

pub fn available(model: &Model, data: &Data, action: Action) -> bool {
    current(model, data).is_some_and(|d| allowed(model, data, d))
        && (action != Action::ConfirmDecision
            || matches!(
                model.overlay,
                Some(Overlay::Approval {
                    choice: Some(_),
                    ..
                })
            ))
}

pub fn act(model: &mut Model, data: &Data, action: Action) -> Vec<Effect> {
    if !available(model, data, action) {
        return vec![];
    }
    let Some(Overlay::Approval {
        thread,
        decision,
        choice,
        ..
    }) = &mut model.overlay
    else {
        return vec![];
    };
    match action {
        Action::Approve => *choice = Some(true),
        Action::Deny => *choice = Some(false),
        Action::ConfirmDecision => {
            let Some(yes) = choice.take() else {
                return vec![];
            };
            model
                .decisions
                .insert((*thread, *decision), Submission::Sending);
            return vec![Effect::Send {
                thread: *thread,
                command: Command::Decide {
                    decision: *decision,
                    answer: DecisionAnswer::Choose {
                        option: if yes { APPROVE } else { DENY }.into(),
                    },
                },
            }];
        }
        _ => {}
    }
    vec![]
}

fn lines(item: &AgentDecision, width: u16) -> Vec<String> {
    let mut rows = Vec::new();
    review::append(&mut rows, &item.question, usize::from(width.max(1)));
    rows
}

pub fn limit(model: &Model, data: &Data, area: Rect) -> Option<usize> {
    Some(
        lines(current(model, data)?, area.width)
            .len()
            .saturating_sub(usize::from(area.height)),
    )
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, layout: &view::Layout) {
    let Some(Overlay::Approval { scroll, choice, .. }) = model.overlay else {
        return;
    };
    let (Some(area), Some(item)) = (layout.overlay, current(model, data)) else {
        return;
    };
    let inner = layout.overlay_rows;
    let rows = lines(item, inner.width);
    let height = usize::from(inner.height);
    let start = scroll.min(rows.len().saturating_sub(height));
    let end = (start + height).min(rows.len());
    let Some(gate) = item.kind.gate() else { return };
    let title = format!(
        " {}  {}-{end}/{} ",
        gate.tool.name(),
        (start + 1).min(end),
        rows.len()
    );
    let hint = match model.decisions.get(&(item.thread, item.decision)) {
        Some(Submission::Unknown) => " Unconfirmed · check history ",
        Some(Submission::Sending) => " Submitting decision… ",
        None if !allowed(model, data, item) => " Read only ",
        None => match choice {
            Some(true) => " Approve? Enter to confirm ",
            Some(false) => " Deny? Enter to confirm ",
            None => " Esc to close ",
        },
    };
    let label = |s: &str| {
        Span::styled(
            view::clip(s, area.width.saturating_sub(2)),
            theme::attention(),
        )
    };
    frame.render_widget(Clear, area);
    frame.render_widget(
        view::pane(model.look)
            .border_style(theme::focused_border())
            .title(label(&title))
            .title_bottom(label(hint)),
        area,
    );
    frame.render_widget(Paragraph::new(rows[start..end].join("\n")), inner);
}
