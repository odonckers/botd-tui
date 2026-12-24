//! One-key hints, rendered and hit-tested from the prefix bindings.
use crate::{
    Data, Focus, Model,
    action::{self, ACTIONS, Action, Context},
    commands, theme, view,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

struct Menu {
    area: Rect,
    lines: Vec<(Line<'static>, Option<Action>)>,
}

fn menu(model: &Model, data: &Data, area: Rect) -> Menu {
    let mut lines = Vec::new();
    let width = if area.width < 56 { area.width } else { 32 };
    let max = usize::from(area.height.saturating_sub(6));
    for (panes, heading) in [(true, "Panes"), (false, "This pane")] {
        let mut entries = Vec::new();
        for spec in ACTIONS.iter().filter(|s| s.context == Context::Panes) {
            let a = spec.action;
            let nav = matches!(
                a,
                Action::OpenPicker
                    | Action::ToggleSide
                    | Action::FocusRight
                    | Action::FocusLeft
                    | Action::FocusUp
                    | Action::FocusDown
                    | Action::FocusNext
            );
            if nav != panes || a == Action::Cancel || !allowed(model, data, a) {
                continue;
            }
            if model.overlay.is_some() && nav && a != Action::OpenPicker {
                continue;
            }
            let key = action::first_key(spec.keys);
            let label = match a {
                Action::Bottom if model.focus == Focus::Side => "Go to last task".into(),
                Action::Tool(_) => format!("Open {}", spec.name),
                _ => commands::help(spec).to_string(),
            };
            let line = Line::from(vec![
                Span::styled(format!("{key:<5}"), theme::chosen()),
                Span::raw(view::clip(&label, width.saturating_sub(9))),
            ]);
            entries.push((line, Some(a)));
        }
        if !entries.is_empty() {
            lines.push((Line::styled(heading, theme::bold()), None));
            lines.extend(entries);
        }
    }
    lines.truncate(max.saturating_sub(1));
    lines.push((
        Line::styled("Esc cancel", theme::dim()),
        Some(Action::Cancel),
    ));
    let height = area
        .height
        .min(u16::try_from(lines.len() + 2).unwrap_or(u16::MAX));
    Menu {
        area: Rect::new(
            area.right() - width - u16::from(area.width > width),
            area.bottom() - height,
            width,
            height,
        ),
        lines,
    }
}

pub fn hit(model: &Model, data: &Data, area: Rect, x: u16, y: u16) -> Option<Action> {
    let m = menu(model, data, area);
    let inner = view::pane(model.look).inner(m.area);
    if !inner.contains((x, y).into()) {
        return None;
    }
    m.lines.get(usize::from(y - inner.y))?.1
}

pub fn reserve(model: &Model, data: &Data, area: &mut Rect) {
    if model.seen_request.is_none() {
        return;
    }
    if model.panes {
        area.height = area
            .height
            .saturating_sub(menu(model, data, *area).area.height);
    }
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, layout: &view::Layout) {
    if !model.panes {
        return;
    }
    let m = menu(model, data, layout.transcript_box);
    let pane = match &model.overlay {
        Some(crate::Overlay::Picker(p)) if p.list == crate::List::Sessions => "Command Center",
        Some(crate::Overlay::Picker(p)) if p.list == crate::List::Contacts => "Contacts",
        Some(crate::Overlay::Picker(_)) => "Picker",
        Some(crate::Overlay::Approval { .. }) => "Approval",
        Some(crate::Overlay::Review { .. }) => "Review",
        Some(crate::Overlay::Help { .. }) => "Keys",
        Some(crate::Overlay::Task { .. }) => "Task",
        Some(crate::Overlay::Details { .. }) => "Details",
        Some(crate::Overlay::Output { .. }) => "Output",
        None => match model.focus {
            Focus::Transcript => "Conversation",
            Focus::Composer(_) => "Composer",
            Focus::Side => "Tasks",
        },
    };
    let mut heading = format!(" Ctrl+X / {pane} ");
    if view::text_width(&heading) > m.area.width {
        heading = if m.area.width >= 8 {
            " Ctrl+X ".into()
        } else {
            String::new()
        };
    }
    let panel = view::pane(model.look)
        .border_style(theme::focused_border())
        .title(Span::styled(heading, theme::bold()));
    frame.render_widget(Clear, m.area);
    let rows: Vec<_> = m.lines.into_iter().map(|(line, _)| line).collect();
    frame.render_widget(Paragraph::new(rows).block(panel), m.area);
}

pub fn allowed(model: &Model, data: &Data, a: Action) -> bool {
    if matches!(a, Action::InspectOutput | Action::ToggleOutput)
        && (model.focus != Focus::Transcript || model.overlay.is_some())
    {
        return false;
    }
    if matches!(a, Action::Top | Action::Bottom) {
        return model.overlay.is_none()
            && match model.focus {
                Focus::Side => crate::side::choices(model, data) > 0,
                Focus::Transcript => model.thread().is_some(),
                Focus::Composer(_) => false,
            };
    }
    commands::allowed(model, data, a)
}
