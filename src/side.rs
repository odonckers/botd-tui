//! The task pane, the task menu and the details overlay: decisions
//! waiting at the top, then each task with its thread tree.
//! The update function hit-tests taps against the same rows.

use botd_client::domain::{Attention, DecisionKind, ThreadId, Timestamp};
use botd_client::protocol::{AgentDecision, Decision, ShellSnapshot};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph};

use crate::model::{Data, Focus, Model};
use crate::tasks::{self, Card, Target};
use crate::theme::{self, Badge, bold, dim};
use crate::view::{clip, focused, pane, text_width};

/// What a tap on a row of the pane does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Opens the session of the decision with this index.
    Decision(usize),
    /// Selects the task with this index and opens its menu.
    Card(usize),
    /// Opens a thread of a task.
    Open(Target),
}

/// One line of the pane and what a tap on it does.
pub struct Row {
    pub line: Line<'static>,
    pub hit: Option<Hit>,
}

/// What a row of the task menu opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPick {
    Details,
    Chat,
    Open(Target),
}

/// One item of the decision queue: a harness's request, or a decision
/// an agent or botd raised.
#[derive(Clone, Copy, Debug)]
pub enum Queued<'a> {
    Request(&'a Decision),
    Agent(&'a AgentDecision),
}

impl Queued<'_> {
    pub const fn thread(self) -> ThreadId {
        match self {
            Self::Request(d) => d.thread,
            Self::Agent(d) => d.thread,
        }
    }

    const fn raised_at(self) -> Timestamp {
        match self {
            Self::Request(d) => d.raised_at,
            Self::Agent(d) => d.raised_at,
        }
    }

    /// The row's mark and words: `!` for what needs an action, `?` for
    /// a question to answer.
    pub fn label(self, shell: &ShellSnapshot) -> String {
        let thread = || {
            shell
                .thread(self.thread())
                .map_or("?", |t| t.title.as_str())
                .to_owned()
        };
        match self {
            Self::Request(_) => format!("! {}", thread()),
            Self::Agent(d) => match d.kind {
                DecisionKind::Question => format!("? {}", d.question),
                // The composer answers questions only: an approval of a
                // held step is answered with `bot decide`.
                DecisionKind::Approval { .. } => format!("! {}", d.question),
                DecisionKind::Attention { cause } => format!("! {}", attention(cause)),
            },
        }
    }
}

/// What an attention item asks of the person, in a few words.
const fn attention(cause: Attention) -> &'static str {
    match cause {
        Attention::MemoryUnreachable => "memory unreachable",
        Attention::CaptureUnfiled { .. } => "a capture was not filed",
        Attention::HopLimit { .. } => "a chain of bots passed max_hops",
    }
}

/// The decision queue, oldest first: harness requests and agent
/// decisions in one list.
pub fn queue(shell: Option<&ShellSnapshot>) -> Vec<Queued<'_>> {
    let Some(shell) = shell else {
        return Vec::new();
    };
    let mut queue: Vec<Queued> = shell
        .decisions
        .iter()
        .map(Queued::Request)
        .chain(shell.agent_decisions.iter().map(Queued::Agent))
        .collect();
    queue.sort_by_key(|q| q.raised_at());
    queue
}

/// How many rows of the pane can be selected: decisions, then tasks.
pub fn choices(model: &Model, data: &Data) -> usize {
    queue(data.live_shell()).len() + tasks::cards(model, data).len()
}

/// The task selected in the pane, if the selection is on a task.
pub fn selected_card(model: &Model, data: &Data) -> Option<Card> {
    let n = model
        .side_selected
        .checked_sub(queue(data.live_shell()).len())?;
    tasks::cards(model, data).into_iter().nth(n)
}

/// The pane's rows at `width`, and the range of rows the selection
/// covers, which the pane keeps in view.
pub fn rows(model: &Model, data: &Data, width: u16) -> (Vec<Row>, (usize, usize)) {
    let Some(shell) = data.live_shell() else {
        return (
            vec![plain(Line::styled("Tasks unavailable", dim()))],
            (0, 0),
        );
    };
    let focus = focused(model) == Some(Focus::Side);
    let mut rows = Vec::new();
    let mut span = (0, 0);
    let queue = queue(Some(shell));
    rows.push(plain(if queue.is_empty() {
        Line::styled("Decisions   none waiting", dim())
    } else {
        Line::styled("Decisions", bold())
    }));
    for (n, decision) in queue.iter().enumerate() {
        let chosen = n == model.side_selected;
        let style = if focus && chosen {
            theme::chosen()
        } else {
            theme::attention()
        };
        if chosen {
            span = (rows.len(), rows.len());
        }
        rows.push(Row {
            line: Line::styled(clip(&decision.label(shell), width), style),
            hit: Some(Hit::Decision(n)),
        });
    }
    let cards = tasks::cards(model, data);
    let spacious = model.size.1 >= 16;
    if !cards.is_empty() && model.size.1 >= 10 {
        rows.push(plain(crate::view::section_rule(model.look, width)));
    }
    if cards.is_empty() {
        rows.push(plain(Line::styled("No tasks yet", dim())));
    }
    for (n, card) in cards.iter().enumerate() {
        if n > 0 && spacious {
            rows.push(plain(Line::default()));
        }
        let chosen = queue.len() + n == model.side_selected;
        let start = rows.len();
        task_rows(&mut rows, model, card, n, width, (focus, chosen));
        if chosen {
            span = (start, rows.len() - 1);
        }
    }
    (rows, span)
}

fn plain(line: Line<'static>) -> Row {
    Row { line, hit: None }
}

/// Keep a task and its optional progress and worker rows together.
fn task_rows(
    rows: &mut Vec<Row>,
    model: &Model,
    card: &Card,
    n: usize,
    width: u16,
    (focus, chosen): (bool, bool),
) {
    let selected = focus && chosen;
    let (mark, style) = card.state.symbol(model);
    let title = clip(&card.title, width.saturating_sub(2));
    let title_style = if selected {
        theme::reversed().patch(bold())
    } else {
        bold()
    };
    let inline = card.doing == card.state.label();
    let mut spans = vec![
        Span::styled(format!("{mark} "), style),
        Span::styled(title, title_style),
    ];
    let used = text_width(&card.title)
        .saturating_add(2)
        .saturating_add(text_width(&card.doing));
    if inline && used.saturating_add(2) <= width {
        spans.push(Span::styled(
            format!("{}{}", " ".repeat(usize::from(width - used)), card.doing),
            dim(),
        ));
    }
    rows.push(Row {
        line: Line::from(spans),
        hit: Some(Hit::Card(n)),
    });
    let detail = |text: &str| Row {
        line: Line::styled(format!("  {}", clip(text, width.saturating_sub(2))), dim()),
        hit: Some(Hit::Card(n)),
    };
    if !inline && !card.doing.is_empty() {
        rows.push(detail(&card.doing));
    }
    let nodes = card.nodes();
    if model.folded.contains(&card.id) {
        let arrow = if model.look.ascii { ">" } else { "▸" };
        rows.push(detail(&format!("{arrow} {} threads", nodes.len())));
    } else {
        for (path, node) in nodes {
            let (mark, style) = node.state.symbol(model);
            let branch = tasks::branch(&path, model.look.ascii);
            let room = width.saturating_sub(text_width(&branch) + 4);
            rows.push(Row {
                line: Line::from(vec![
                    Span::styled(format!("  {branch}"), dim()),
                    Span::styled(format!("{mark} "), style),
                    Span::raw(clip(&node.title, room)),
                ]),
                hit: Some(Hit::Open(node.target)),
            });
        }
    }
}

/// The first row the pane shows, so the selection stays in view.
pub fn first_row(span: (usize, usize), height: u16) -> usize {
    let height = usize::from(height).max(1);
    (span.1 + 1).saturating_sub(height).min(span.0)
}

fn block(model: &Model, data: &Data, width: u16) -> Block<'static> {
    let active = focused(model) == Some(Focus::Side);
    let mut title = Vec::new();
    let label = " Tasks ";
    let room = width.saturating_sub(text_width(label));
    if active
        && model.panes
        && let Some(badge) = Badge::Pane.fit(room)
    {
        title.push(badge);
    }
    let remaining = room.saturating_sub(title.first().map_or(0, |s| text_width(&s.content)));
    title.push(Span::styled(
        label,
        if active { theme::chosen() } else { bold() },
    ));
    let total = choices(model, data);
    if active && total > 0 {
        let count = format!(" {} of {total} ", model.side_selected.min(total - 1) + 1);
        if text_width(&count) <= remaining {
            title.push(Span::styled(count, theme::accent()));
        }
    }
    Block::new()
        .title_top(Line::from(title))
        .padding(Padding::horizontal(1))
}

/// Where the pane's rows are drawn inside `area`.
pub fn inner(model: &Model, data: &Data, area: Rect) -> Rect {
    block(model, data, area.width).inner(area)
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, area: Rect) {
    frame.render_widget(Clear, area);
    frame.render_widget(block(model, data, area.width), area);
    let inner = inner(model, data, area);
    let (rows, span) = rows(model, data, inner.width);
    let first = first_row(span, inner.height);
    let lines: Vec<Line> = rows.into_iter().skip(first).map(|r| r.line).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The task menu's rows: details, chat, then each thread of the tree.
pub fn menu(model: &Model, card: &Card, width: u16) -> Vec<(Line<'static>, MenuPick)> {
    let mut rows = vec![
        (
            Line::from(vec![
                Span::styled("d ", theme::accent()),
                Span::raw("Details"),
            ]),
            MenuPick::Details,
        ),
        (
            Line::from(vec![Span::styled("c ", theme::accent()), Span::raw("Chat")]),
            MenuPick::Chat,
        ),
    ];
    for (path, node) in card.nodes() {
        let (mark, style) = node.state.symbol(model);
        let branch = tasks::branch(&path, model.look.ascii);
        let room = width.saturating_sub(text_width(&branch) + 6);
        rows.push((
            Line::from(vec![
                Span::raw("  "),
                Span::styled(branch, dim()),
                Span::styled(format!("{mark} "), style),
                Span::raw(clip(&node.title, room)),
            ]),
            MenuPick::Open(node.target),
        ));
    }
    rows
}

pub fn draw_menu(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    (card, selected): (tasks::CardId, usize),
    (area, inner): (Rect, Rect),
) {
    frame.render_widget(Clear, area);
    let Some(card) = tasks::card(model, data, card) else {
        return;
    };
    let (mark, mark_style) = card.state.symbol(model);
    frame.render_widget(
        pane(model.look)
            .border_style(theme::focused_border())
            .title(Line::from(vec![
                Span::raw(" "),
                Span::styled(format!("{mark} "), mark_style),
                Span::styled(
                    format!("{} ", clip(&card.title, area.width.saturating_sub(8))),
                    theme::accent().add_modifier(Modifier::BOLD),
                ),
            ])),
        area,
    );
    let lines: Vec<Line> = menu(model, &card, inner.width)
        .into_iter()
        .enumerate()
        .map(|(n, (line, _))| {
            let mut spans = vec![if n == selected {
                Span::styled("› ", theme::chosen())
            } else {
                Span::raw("  ")
            }];
            spans.extend(line.spans.into_iter().map(|span| {
                if n == selected && span.style == Style::new() {
                    span.style(theme::chosen())
                } else {
                    span
                }
            }));
            Line::from(spans)
        })
        .collect();
    let first = first_row((selected, selected), inner.height);
    frame.render_widget(Paragraph::new(lines[first..].to_vec()), inner);
}

pub fn draw_details(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    (target, scroll): (Target, u16),
    (area, inner): (Rect, Rect),
) {
    frame.render_widget(Clear, area);
    let (title, lines) = tasks::details(model, data, target, inner.width);
    frame.render_widget(
        pane(model.look)
            .border_style(theme::focused_border())
            .title(Span::styled(
                format!(" {} ", clip(&title, area.width.saturating_sub(4))),
                theme::accent().add_modifier(Modifier::BOLD),
            )),
        area,
    );
    let skip = usize::from(scroll).min(lines.len().saturating_sub(1));
    frame.render_widget(Paragraph::new(lines[skip..].to_vec()), inner);
}
