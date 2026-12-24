//! A tab remembers only a thread ID. Its title, activity and availability
//! always come from the live shell on the current connection.
use crate::{Action, Data, Host, Model, contacts, theme, update, view};
use botd_client::{
    domain::ThreadId,
    protocol::{ThreadStatus, ThreadSummary},
};
use ratatui::{Frame, layout::Rect, text::Line};

fn thread<'a>(data: &Data<'a>, id: ThreadId) -> Option<&'a ThreadSummary> {
    data.live_shell()?.thread(id).filter(|t| !t.archived)
}

pub(super) fn active(model: &Model, data: &Data) -> Option<usize> {
    if model.host != Host::Plain || model.overlay.is_some() || model.tabs.len() < 2 {
        return None;
    }
    let id = model.thread()?;
    thread(data, id)?;
    model.tabs.iter().position(|tab| *tab == id)
}

pub(super) fn add(model: &mut Model, data: &Data, id: ThreadId) {
    for tab in [model.thread(), Some(id)].into_iter().flatten() {
        if thread(data, tab).is_some() && !model.tabs.contains(&tab) {
            model.tabs.push(tab);
        }
    }
}

pub(super) fn replace(model: &mut Model, id: ThreadId) {
    if !model.tabs.contains(&id) && !model.tabs.is_empty() {
        if let Some(index) = model
            .tabs
            .iter()
            .position(|tab| Some(*tab) == model.thread())
        {
            model.tabs[index] = id;
        } else {
            model.tabs.push(id);
        }
    }
}

pub(super) fn select(model: &mut Model, data: &Data, id: ThreadId) {
    if model.thread() != Some(id) && thread(data, id).is_some() {
        update::open(model, view::Pick::Thread(id));
    }
}

pub(super) fn navigate(model: &mut Model, data: &Data, action: Action) {
    let Some(start) = active(model, data) else {
        return;
    };
    let n = model.tabs.len();
    for offset in 1..n {
        let step = if action == Action::PreviousTab {
            n - offset
        } else {
            offset
        };
        let id = model.tabs[(start + step) % n];
        if thread(data, id).is_some() {
            if action == Action::CloseTab {
                model.tabs.remove(start);
            }
            select(model, data, id);
            return;
        }
    }
    model.tabs.clear();
}

pub(super) fn layout(model: &Model, data: &Data, area: &mut Rect) -> Vec<(Rect, ThreadId)> {
    let Some(current) = active(model, data) else {
        return vec![];
    };
    if area.height < 6 || area.width < 8 {
        return vec![];
    }
    let count = u16::try_from(model.tabs.len())
        .unwrap_or(u16::MAX)
        .min((area.width / 16).max(2));
    let width = (area.width / count).min(30);
    let first = (current + 1).saturating_sub(usize::from(count));
    let y = area.y;
    area.y += 1;
    area.height -= 1;
    (0..count)
        .map(|i| {
            (
                Rect::new(area.x + i * width, y, width, 1),
                model.tabs[first + usize::from(i)],
            )
        })
        .collect()
}

pub(super) fn draw(frame: &mut Frame, model: &Model, data: &Data, tabs: &[(Rect, ThreadId)]) {
    for &(area, id) in tabs {
        let selected = model.thread() == Some(id);
        let Some(t) = thread(data, id) else {
            frame.render_widget(Line::styled(" unavailable", theme::dim()), area);
            continue;
        };
        let (marker, style) = if t.open_decisions > 0 {
            ("!", theme::attention())
        } else if t.status == ThreadStatus::Running {
            ("*", theme::working())
        } else {
            (" ", theme::dim())
        };
        let title = view::clip(&contacts::clean(&t.title), area.width.saturating_sub(3));
        let tab = Line::styled(
            format!(" {marker} {title}"),
            if selected { theme::selection() } else { style },
        );
        frame.render_widget(tab, area);
    }
}
