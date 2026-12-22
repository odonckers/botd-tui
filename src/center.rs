//! A single projection drives passive navigation, keyboard picks and pointer hits.
use crate::{
    Data, List, Model, Overlay, Picker, theme,
    view::{self, Pick, PickerRow},
};
use botd_client::{
    Status, SyncState,
    protocol::{Role, ThreadStatus},
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Clear,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Needs,
    Working,
}
const FILTERS: [(Filter, &str); 3] = [
    (Filter::All, "All"),
    (Filter::Needs, "Needs you"),
    (Filter::Working, "Working"),
];

pub fn focused(model: &Model) -> Option<&Picker> {
    match &model.overlay {
        Some(Overlay::Picker(p)) if p.list == List::Sessions => Some(p),
        _ => None,
    }
}

pub(crate) fn selected_thread(model: &Model, data: &Data) -> Option<botd_client::domain::ThreadId> {
    let index = focused(model)?.selected;
    match rows(model, data).get(index)?.pick {
        Pick::Thread(id) => Some(id),
        _ => None,
    }
}

/// Rebase before processing input, even if the key beat the mirror's
/// Changed notification. An absent target is one past the last row until
/// it returns or the user explicitly moves the highlight.
pub fn reconcile(model: &mut Model, data: &Data) {
    if focused(model).is_none() {
        return;
    }
    let Some((status, destination)) = &model.seen_session else {
        return;
    };
    let current = rows(model, data);
    let selected = current
        .iter()
        .position(|row| status == data.status && row.pick == *destination)
        .unwrap_or(current.len());
    if let Some(Overlay::Picker(p)) = &mut model.overlay {
        p.selected = selected;
    }
}

pub fn select(p: &mut Picker, filter: Option<Filter>) {
    p.selected = 0;
    p.filter = filter.unwrap_or(match p.filter {
        Filter::All => Filter::Needs,
        Filter::Needs => Filter::Working,
        Filter::Working => Filter::All,
    });
}

struct Entry {
    group: String,
    row: PickerRow,
}
#[derive(Default)]
struct Directory {
    entries: Vec<Entry>,
    counts: [usize; 3],
    live: bool,
    unknown: bool,
}

fn directory(model: &Model, data: &Data) -> Directory {
    let mut dir = Directory::default();
    let (Some(shell), Status::Connected { role, .. }, SyncState::Live) =
        (data.shell(), data.status, &data.shell.sync)
    else {
        return dir;
    };
    dir.live = true;
    let picker = focused(model);
    let filter = picker.map_or(Filter::All, |p| p.filter);
    let query = picker.map_or("", |p| p.query.trim());
    let lower = query.to_lowercase();
    let group = |id| {
        shell.project(id).map_or_else(
            || "Other sessions".into(),
            |p| {
                if shell
                    .projects
                    .iter()
                    .any(|q| q.id != id && q.title == p.title)
                {
                    format!("{} ({})", p.title, p.root)
                } else {
                    p.title.clone()
                }
            },
        )
    };
    let can_start = *role == Role::Operator && filter == Filter::All;
    let mut add = |project: String, row: PickerRow| {
        if [project.as_str(), &row.label, &row.detail]
            .iter()
            .any(|s| s.to_lowercase().contains(&lower))
        {
            dir.entries.push(Entry {
                group: project,
                row,
            });
        }
    };
    let new = |root: &str, title: &str| PickerRow {
        label: format!("+ New session in {title}"),
        detail: String::new(),
        pick: Pick::New(root.into()),
    };
    let home = shell.projects.iter().find(|p| p.root == model.home);
    let here = home.map_or_else(|| view::folder_name(&model.home), |p| group(p.id));
    if can_start && !model.home.is_empty() {
        add(here.clone(), new(&model.home, &here));
    }
    let mut threads: Vec<_> = shell.threads.iter().filter(|t| !t.archived).collect();
    threads.sort_by_key(|t| (t.open_decisions == 0, std::cmp::Reverse(t.last_activity_at)));
    for t in threads {
        let needs = t.open_decisions > 0;
        let working = t.status == ThreadStatus::Running;
        dir.counts[0] += 1;
        dir.counts[1] += usize::from(needs);
        dir.counts[2] += usize::from(working);
        dir.unknown |= t.status == ThreadStatus::Unknown;
        if filter == Filter::Needs && !needs || filter == Filter::Working && !working {
            continue;
        }
        let state = match t.status {
            ThreadStatus::Running => "working",
            ThreadStatus::Waiting => "waiting",
            ThreadStatus::Idle => "idle",
            ThreadStatus::Unknown => "unknown",
        };
        let detail: String = if needs {
            format!("needs you / {state}")
        } else {
            state.into()
        };
        add(
            if picker.is_some_and(|p| p.by_state) {
                detail.clone()
            } else {
                group(t.project)
            },
            PickerRow {
                label: t.title.clone(),
                detail,
                pick: Pick::Thread(t.id),
            },
        );
    }
    if can_start {
        for p in &shell.projects {
            if p.root != model.home {
                add(group(p.id), new(&p.root, &p.title));
            }
        }
        if query.starts_with(['/', '~', '.']) {
            add("Folder".into(), new(query, query));
        }
    }
    dir.entries
        .sort_by(|a, b| (a.group != here, &a.group).cmp(&(b.group != here, &b.group)));
    dir
}

pub fn rows(model: &Model, data: &Data) -> Vec<PickerRow> {
    directory(model, data)
        .entries
        .into_iter()
        .map(|e| e.row)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Filter(Filter),
    Entry(usize, Pick),
}
type Row = (Line<'static>, Option<Hit>);

fn lines(model: &Model, data: &Data, area: Rect) -> Vec<Row> {
    let dir = directory(model, data);
    let p = focused(model);
    let mut top = header(model, area, &dir);
    let height = usize::from(area.height).saturating_sub(top.len());
    let mut body = vec![];
    let mut group = None;
    let mut end = 0;
    for (i, entry) in dir.entries.iter().enumerate() {
        if group != Some(&entry.group) {
            if group.is_some() && area.height >= 15 {
                body.push((Line::default(), None));
            }
            group = Some(&entry.group);
            body.push((
                Line::styled(view::clip(&entry.group, area.width), theme::bold()),
                None,
            ));
        }
        let row = &entry.row;
        let current = matches!(row.pick,Pick::Thread(t) if Some(t)==model.thread());
        let selected = p.map_or(current, |p| p.selected == i);
        let mark = if selected {
            "> "
        } else if current {
            "* "
        } else {
            "  "
        };
        let style = if current {
            theme::chosen()
        } else {
            ratatui::style::Style::default()
        };
        let target = Some(Hit::Entry(i, row.pick.clone()));
        let label = view::clip(&row.label, area.width.saturating_sub(2));
        body.push((
            theme::list_row(Line::styled(label, style), selected, mark, p.is_some()),
            target.clone(),
        ));
        if selected {
            end = body.len();
        }
        if !row.detail.is_empty() {
            let style = if row.detail.starts_with("needs") {
                theme::attention()
            } else {
                theme::dim()
            };
            body.push((
                theme::list_row(
                    Line::styled(row.detail.clone(), style),
                    selected,
                    "  ",
                    false,
                ),
                target,
            ));
            if selected && height > 1 {
                end = body.len();
            }
        }
    }
    if !body.is_empty() && p.is_some_and(|picker| picker.selected >= dir.entries.len()) {
        body.insert(
            0,
            (Line::styled("Select a session", theme::attention()), None),
        );
    }
    if body.is_empty() {
        let msg = if !dir.live {
            "Sessions unavailable"
        } else if p.is_some_and(|p| p.filter == Filter::Working) && dir.unknown {
            "Working state unknown"
        } else {
            "No matching sessions"
        };
        body.push((Line::styled(msg, theme::dim()), None));
    }
    top.extend(
        body.into_iter()
            .skip(end.saturating_sub(height))
            .take(height),
    );
    top
}

fn block(model: &Model) -> ratatui::widgets::Block<'static> {
    let style = if focused(model).is_some() {
        theme::focused_border()
    } else {
        theme::quiet_border()
    };
    ratatui::widgets::Block::new()
        .borders(ratatui::widgets::Borders::RIGHT)
        .border_set(model.look.border_set())
        .padding(ratatui::widgets::Padding::horizontal(1))
        .border_style(style)
        .title(Span::styled(" Command Center ", theme::bold()))
}

/// Only keep destinations for visible rows. No labels, messages or task text.
#[derive(Clone, Debug)]
pub struct Targets {
    area: Rect,
    status: Status,
    hits: Vec<Option<Hit>>,
}

impl Targets {
    fn new(area: Rect, data: &Data, rows: Vec<Row>) -> Self {
        Self {
            area,
            status: data.status.clone(),
            hits: rows
                .into_iter()
                .take(usize::from(area.height))
                .map(|r| r.1)
                .collect(),
        }
    }
}

/// Mirrors the next frame for callers driving update without the runtime.
pub fn targets(model: &Model, data: &Data) -> Option<Targets> {
    if model.size.0 < 128 && focused(model).is_none() {
        return None;
    }
    let area = block(model).inner(view::layout(model, data).center?);
    Some(Targets::new(area, data, lines(model, data, area)))
}

pub fn hit(model: &Model, data: &Data, area: Rect, y: u16) -> Option<Hit> {
    let inner = block(model).inner(area);
    let seen = model.center_targets.as_ref()?;
    if seen.area != inner || &seen.status != data.status {
        return None;
    }
    let index = usize::from(y.checked_sub(inner.y)?);
    let target = seen.hits.get(index)?.as_ref()?;
    let current = lines(model, data, inner).into_iter().nth(index)?.1?;
    (target == &current).then_some(current)
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, area: Rect) -> Targets {
    let panel = block(model);
    let inner = panel.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(panel, area);
    let rows = lines(model, data, inner);
    for (row, (line, _)) in inner.rows().zip(&rows) {
        frame.render_widget(line, row);
    }
    Targets::new(inner, data, rows)
}

fn header(model: &Model, area: Rect, dir: &Directory) -> Vec<Row> {
    let p = focused(model);
    let filter = p.map_or(Filter::All, |p| p.filter);
    let mut top = vec![];
    if p.is_some()
        && model.size.0 < 112
        && let Some(msg) = &model.notice
    {
        top.push((
            Line::styled(view::clip(msg, area.width), theme::attention()),
            None,
        ));
    }
    if area.height >= 8 {
        top.push((
            Line::styled(
                if p.is_some_and(|p| p.by_state) {
                    "Sessions by state    ^G"
                } else if p.is_some() {
                    "Sessions by project  ^G"
                } else {
                    "Sessions by project"
                },
                theme::dim(),
            ),
            None,
        ));
        for (i, (kind, name)) in FILTERS.into_iter().enumerate() {
            let count = match (dir.live, i, dir.unknown, dir.counts[i]) {
                (false, ..) | (true, 2, true, 0) => "?".into(),
                (true, 2, true, n) => format!("{n}+"),
                (_, _, _, n) => n.to_string(),
            };
            let (mark, style) = if kind == filter {
                ("> ", theme::bold())
            } else {
                ("  ", theme::dim())
            };
            let pad = usize::from(area.width).saturating_sub(2 + name.len() + count.len());
            top.push((
                theme::list_row(
                    Line::styled(format!("{name}{}{count}", " ".repeat(pad)), style),
                    kind == filter,
                    mark,
                    false,
                ),
                Some(Hit::Filter(kind)),
            ));
        }
    }
    if let Some(p) = p
        && area.height >= 3
    {
        let prompt = if p.query.is_empty() {
            "Search    Tab filter".into()
        } else {
            format!("Find {}", p.query)
        };
        top.push((Line::styled(prompt, theme::accent()), None));
    }
    if area.height >= 10 {
        top.push((view::section_rule(model.look, area.width), None));
    }
    top
}
