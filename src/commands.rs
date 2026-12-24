//! Command discovery over ACTIONS. A key binding that depends on an editor
//! mode, selected item or approval is a reference, never a synthetic keypress.
use crate::{
    Data, Effect, Focus, Mode, Model, Screen,
    action::{self, ACTIONS, Action as A, Context as C, Spec},
    contacts, theme, update,
    view::{self, Pick, PickerRow},
};
use botd_client::{
    Status, SyncState,
    domain::{RequestId, TurnId},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    screen: Screen,
    status: Status,
    turn: Option<TurnId>,
    request: Option<RequestId>,
    live: bool,
}
impl Scope {
    pub fn current(model: &Model, data: &Data) -> Self {
        let thread = data.mirror(model).and_then(|m| m.stream.thread());
        Self {
            screen: model.screen.clone(),
            status: data.status.clone(),
            turn: thread
                .and_then(|t| t.in_flight_turn())
                .map(botd_client::domain::Turn::id),
            request: thread
                .and_then(crate::transcript::open_request)
                .map(botd_client::domain::Request::id),
            live: live(model, data),
        }
    }
}

fn live(model: &Model, data: &Data) -> bool {
    matches!(data.status, Status::Connected { .. })
        && data.shell.sync == SyncState::Live
        && (model.thread().is_none()
            || (data.thread.is_some_and(|v| v.sync == SyncState::Live)
                && data.mirror(model).is_some()))
}

#[derive(Clone, Debug)]
pub struct Slash {
    scope: Scope,
    query: String,
    index: usize,
    confirm: Option<A>,
    seen: Vec<(C, A)>,
}

fn category(a: A) -> &'static str {
    match a {
        A::Interrupt | A::Send | A::Answer(_) | A::FetchOutput => "daemon",
        A::Tool(_) => "tools",
        _ => "local",
    }
}
fn name(s: &Spec) -> &'static str {
    match s.action {
        A::OpenPicker => "sessions",
        A::ToggleSide => "tasks",
        A::InspectOutput => "omitted",
        A::ToggleOutput => "output",
        _ => s.name,
    }
}
pub fn help(s: &Spec) -> &'static str {
    match s.action {
        A::OpenPicker => "Open Command Center",
        A::Contacts => "Browse contacts",
        A::ToggleSide => "Toggle Tasks",
        A::Help => "Show keyboard shortcuts",
        A::FocusRight => "Focus Tasks",
        A::FocusUp => "Focus conversation",
        A::FocusDown => "Focus composer",
        A::FocusLeft => "Return to conversation",
        A::FocusNext => "Cycle focus",
        A::Palette => "Find commands",
        A::Top => "Go to first row",
        A::Bottom => "Follow latest",
        A::Quit => "Quit botui",
        A::ToggleOutput => "Expand or fold output",
        A::Interrupt => "Interrupt current turn",
        _ => s.description,
    }
}

pub fn allowed(model: &Model, data: &Data, a: A) -> bool {
    match a {
        A::Answer(_) | A::Send | A::WriteContact | A::Interrupt | A::Compose => {
            contacts::operator(data.status)
                && live(model, data)
                && (a != A::Interrupt || view::turn_in_flight(model, data))
        }
        A::SessionModel => {
            matches!(model.screen, Screen::Draft { .. })
                && model.draft_key().is_some()
                && contacts::operator(data.status)
                && live(model, data)
        }
        A::PreviousTab | A::NextTab | A::CloseTab => crate::tabs::active(model, data).is_some(),
        A::Tool(kind) => crate::tools::available(model, data, kind),
        A::ToggleOutput => data
            .mirror(model)
            .is_some_and(crate::transcript::has_output),
        A::InspectOutput | A::FetchOutput | A::NewerOutput | A::OlderOutput => {
            crate::output::available(model, data)
        }
        A::Top | A::Bottom | A::HalfUp | A::HalfDown => model.thread().is_some(),
        A::ToggleSide => model.screen != Screen::Empty,
        A::FocusLeft => model.focus == Focus::Side,
        A::FocusRight => model.focus != Focus::Side && model.screen != Screen::Empty,
        A::FocusUp => matches!(model.focus, Focus::Composer(_)),
        A::FocusDown => {
            model.focus == Focus::Transcript
                && model.draft_key().is_some()
                && contacts::operator(data.status)
        }
        A::Details | A::Chat | A::Fold | A::Unfold => {
            model.focus == Focus::Side && crate::side::selected_card(model, data).is_some()
        }
        _ => true,
    }
}

fn callable(s: &Spec) -> bool {
    match s.context {
        C::Panes => !matches!(
            s.action,
            A::Cancel | A::Palette | A::InspectOutput | A::ToggleOutput | A::Top | A::Bottom
        ),
        C::Global => s.action == A::Contacts,
        C::Transcript => matches!(
            s.action,
            A::ToggleOutput | A::InspectOutput | A::Top | A::Bottom | A::HalfDown | A::HalfUp
        ),
        C::Side => matches!(s.action, A::Chat | A::Details | A::Fold | A::Unfold),
        C::Always => s.action == A::Interrupt,
        _ => false,
    }
}

fn search(model: &Model, data: &Data, query: &str, keys: bool) -> Vec<&'static Spec> {
    let lower = query.trim().trim_start_matches('/').to_lowercase();
    let (namespace, word) = lower.split_once(':').unwrap_or(("", &lower));
    let mut found = vec![];
    for s in ACTIONS {
        let run = callable(s);
        let reference =
            keys && !run && matches!(s.action, A::Details | A::Chat | A::Fold | A::Unfold);
        if !run && matches!(s.action, A::Answer(_)) && model.seen_request.is_none() {
            continue;
        }
        if (!run && (!keys || lower.is_empty())) || (!reference && !allowed(model, data, s.action))
        {
            continue;
        }
        let group = category(s.action);
        if !namespace.is_empty()
            && namespace != group
            && namespace != s.context.name()
            && namespace != "keys"
        {
            continue;
        }
        let alias = s.bar.unwrap_or("");
        let text = format!(
            "{} {} {} {} {} {} {}",
            name(s),
            alias,
            s.name,
            s.description,
            help(s),
            group,
            s.context.name()
        )
        .to_lowercase();
        if text.contains(word) {
            found.push(s);
        }
    }
    found.sort_by_key(|s| {
        (
            !callable(s),
            !word.is_empty() && ![name(s), s.name, s.bar.unwrap_or("")].contains(&word),
            !name(s).starts_with(word),
            match s.action {
                A::OpenPicker => 0,
                A::ToggleSide => 1,
                A::Contacts => 2,
                A::Help => 3,
                _ => 4,
            },
        )
    });
    found
}

pub fn rows(model: &Model, data: &Data, query: &str) -> Vec<PickerRow> {
    search(model, data, query, false)
        .into_iter()
        .map(|s| PickerRow {
            label: format!(
                "{:<10} {:<10}",
                s.bar.unwrap_or_else(|| name(s)),
                action::key_label(s.keys)
            ),
            detail: s.description.into(),
            pick: Pick::Run(s.context, s.action),
        })
        .collect()
}

fn identity(found: &[&Spec]) -> Vec<(C, A)> {
    found.iter().map(|s| (s.context, s.action)).collect()
}

pub fn key(model: &mut Model, data: &Data, key: KeyEvent) -> Option<Vec<Effect>> {
    let plain = (key.modifiers - KeyModifiers::SHIFT).is_empty();
    let Some(mut slash) = model.slash.take() else {
        if key.code != KeyCode::Char('/')
            || !plain
            || model.overlay.is_some()
            || model.panes
            || model.focus != Focus::Composer(Mode::Insert)
            || model.draft().is_some_and(|d| !d.text.is_empty())
        {
            return None;
        }
        model.slash = Some(Slash {
            scope: Scope::current(model, data),
            query: String::new(),
            index: 0,
            confirm: None,
            seen: identity(&search(model, data, "", true)),
        });
        return Some(vec![]);
    };
    let found = search(model, data, &slash.query, true);
    if key.code == KeyCode::Esc {
        return Some(vec![]);
    }
    if slash.scope != Scope::current(model, data)
        || model.focus != Focus::Composer(Mode::Insert)
        || model.overlay.is_some()
        || slash.seen != identity(&found)
    {
        model.notice = Some("Command context changed. Reopen /".into());
        return Some(vec![]);
    }
    let mut literal = false;
    match key.code {
        KeyCode::Up => slash.index = slash.index.saturating_sub(1),
        KeyCode::Down => slash.index = (slash.index + 1).min(found.len().saturating_sub(1)),
        KeyCode::Backspace => {
            if slash.query.pop().is_none() {
                return Some(vec![]);
            }
            slash.index = 0;
        }
        KeyCode::Char('v') if key.modifiers == KeyModifiers::CONTROL => literal = true,
        KeyCode::Char(c) if plain => {
            slash.query.push(c);
            slash.index = 0;
            literal = c == '/' || c.is_whitespace() || slash.query.len() > 128;
        }
        KeyCode::Enter if key.modifiers.is_empty() => {
            model.slash = Some(slash.clone());
            let available = palette_height(view::layout(model, data).transcript.height);
            if available < 2 {
                model.notice = Some("More rows needed for commands".into());
                return Some(vec![]);
            }
            model.slash = None;
            if let Some(s) = found.get(slash.index) {
                if !callable(s) {
                    model.slash = Some(slash);
                    return Some(vec![]);
                }
                if matches!(s.action, A::Interrupt | A::Tool(_) | A::Quit)
                    && slash.confirm != Some(s.action)
                {
                    slash.confirm = Some(s.action);
                    model.slash = Some(slash);
                    return Some(vec![]);
                }
                return Some(update::run(model, s.context, s.action, data));
            }
            literal = true;
        }
        _ => {
            model.slash = Some(slash);
            return Some(vec![]);
        }
    }
    if literal {
        update::paste(model, &format!("/{}", slash.query));
    } else {
        slash.confirm = None;
        slash.seen = identity(&search(model, data, &slash.query, true));
        model.slash = Some(slash);
    }
    Some(vec![])
}

pub fn palette_height(height: u16) -> u16 {
    // A short terminal can trade context for one command and its hint.
    height.saturating_sub(3).max(height.min(2)).min(7)
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, layout: &view::Layout) {
    let Some(slash) = &model.slash else {
        return;
    };
    let area = layout.transcript;
    let found = search(model, data, &slash.query, true);
    let height = palette_height(area.height);
    let room = usize::from(height.saturating_sub(1));
    let first = (slash.index + 1).saturating_sub(room);
    let mut lines = Vec::new();
    let width = area.width;
    let left = (width / 3).clamp(10, 19);
    for (i, s) in found.iter().enumerate().skip(first).take(room) {
        let cmd = view::clip(&format!("/{}", name(s)), left);
        let description = if callable(s) {
            help(s).to_owned()
        } else {
            format!("{}  {}", s.context.name(), action::key_label(s.keys))
        };
        let mut line = Line::from(vec![
            Span::styled(
                format!("{cmd:<width$} ", width = usize::from(left)),
                theme::bold(),
            ),
            Span::raw(view::clip(&description, width.saturating_sub(left + 1))),
        ]);
        if i == slash.index {
            line = line.style(theme::reversed());
        }
        lines.push(line);
    }
    let hint = match found.get(slash.index) {
        _ if slash.confirm.is_some() => "Enter again to confirm / Esc cancel".into(),
        None if slash.query.starts_with("harness:") => "No harness catalog".into(),
        None if slash.query.starts_with("daemon:") => "No available operations".into(),
        None => "No match / ^V literal".into(),
        Some(s) if !callable(s) => format!("Key only / {}", s.description),
        Some(s) => format!("{}  Enter select", category(s.action)),
    };
    lines.push(Line::styled(view::clip(&hint, width), theme::dim()));
    let h = u16::try_from(lines.len()).unwrap_or(height).min(height);
    let rect = Rect::new(area.x, area.bottom() - h, width, h);
    frame.render_widget(Clear, rect);
    frame.render_widget(Paragraph::new(lines), rect);
    let input = layout.composer;
    frame.render_widget(Clear, input);
    let text = view::clip(&format!("/{}", slash.query), input.width.saturating_sub(1));
    if !input.is_empty() {
        frame.set_cursor_position((
            input.x + view::text_width(&text).min(input.width - 1),
            input.y,
        ));
    }
    frame.render_widget(Paragraph::new(text).style(model.look.input()), input);
}

pub fn literal(model: &mut Model, data: &Data) {
    if let Some(s) = model.slash.take()
        && s.scope == Scope::current(model, data)
    {
        update::paste(model, &format!("/{}", s.query));
    }
}
pub fn refresh(model: &mut Model, data: &Data) {
    if model.slash.is_some()
        && (model.focus != Focus::Composer(Mode::Insert)
            || model.overlay.is_some()
            || model.draft().is_some_and(|d| !d.text.is_empty()))
    {
        model.slash = None;
    }
    if model.command_scope.is_some()
        && !matches!(&model.overlay,Some(crate::Overlay::Picker(p)) if p.list==crate::List::Commands)
    {
        model.command_scope = None;
    }
    if let Some(s) = &model.slash
        && s.scope != Scope::current(model, data)
    {
        model.slash = None;
        model.notice = Some("Command context changed".into());
    }
}
