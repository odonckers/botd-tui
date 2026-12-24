//! Layout and drawing. Both are functions of the model and the mirrors:
//! the update function hit-tests pointer events against the same layout
//! the frame is drawn from.

use botd_client::domain::ThreadId;
use botd_client::protocol::ThreadStatus;
use botd_client::{Status, SyncState};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph};
use unicode_width::UnicodeWidthChar;

use crate::action::{self, ACTIONS, Action, Context};
use crate::avatar::{self, Icon, Slot};
use crate::model::{Data, Focus, Host, List, Mode, Model, Overlay, Screen};
use crate::theme::{self, Badge, Look, bold, dim, reversed};
use crate::tools::ToolKind;
use crate::transcript;
use crate::update::contexts;
use crate::vim::selection;

/// From this width the task pane sits beside the conversation.
pub const WIDE: u16 = 80;
const SIDE_WIDTH: u16 = 32;
const COMPOSER_MAX_LINES: u16 = 6;
/// The longest answer label in the options bar, which at narrow widths is
/// a third of the width. The conversation shows it whole.
const BAR_LABEL: u16 = 24;

/// Where everything is for the model's size.
#[derive(Debug, Default)]
pub struct Layout {
    pub center: Option<Rect>,
    pub tabs: Vec<(Rect, ThreadId)>,
    /// The conversation's box, with the session's title on its top edge,
    /// and the lines of text inside it.
    pub transcript_box: Rect,
    pub transcript: Rect,
    /// The composer's box, with the mode on its top edge, and the rows of
    /// text inside it.
    pub composer_box: Rect,
    pub composer: Rect,
    /// The task pane: beside the conversation when wide, over it when
    /// narrow and opened.
    pub side: Option<Rect>,
    pub side_overlay: bool,
    pub bar: Rect,
    pub bar_targets: Vec<(Rect, Action)>,
    /// The floating overlay's box and the rows inside it.
    pub overlay: Option<Rect>,
    pub overlay_rows: Rect,
}

pub fn is_wide(model: &Model) -> bool {
    model.size.0 >= WIDE
}

/// Whether the task pane is on screen.
pub fn side_visible(model: &Model) -> bool {
    is_wide(model) != model.side_toggled
}

pub fn pane(look: Look) -> Block<'static> {
    Block::new()
        .borders(Borders::TOP | Borders::BOTTOM)
        .border_set(look.border_set())
        .padding(Padding::horizontal(2))
}

fn conversation_panel(look: Look) -> Block<'static> {
    Block::new()
        .borders(Borders::TOP)
        .border_set(look.border_set())
        .padding(Padding::horizontal(1))
}

/// Keep one line for input. Short windows drop the upper spacer first.
/// A question takes precedence over the mode line if only two rows fit.
fn composer_size(model: &Model, main: Rect) -> (u16, Padding) {
    if model.draft_key().is_none() {
        return (0, Padding::ZERO);
    }
    let (text, cursor) = model
        .draft()
        .map_or(("", 0), |d| (d.text.as_str(), d.cursor));
    let rows = n16(
        composer_wrap(text, cursor, usize::from(main.width.saturating_sub(4)))
            .0
            .len(),
    )
    .min(COMPOSER_MAX_LINES);
    let limit = main.height.saturating_sub(2).max(2).min(main.height);
    let top = u16::from(limit >= 2 && (model.answering.is_some() || main.height >= rows + 12));
    let bottom = u16::from(limit > top + 1);
    (
        (rows + top + bottom).min(limit),
        Padding::new(1, 1, top, bottom),
    )
}

pub fn section_rule(look: Look, width: u16) -> Line<'static> {
    Line::styled(
        look.border_set().horizontal_top.repeat(usize::from(width)),
        dim(),
    )
}

pub fn layout(model: &Model, data: &Data) -> Layout {
    let (width, height) = model.size;
    let entries = bar_entries(model, data);
    let (bar_lines, targets) = place_bar(&entries, width);
    // Every entry stays reachable: the bar takes the lines it needs, up to
    // half the screen.
    let bar_height = n16(bar_lines).clamp(1, (height / 2).max(1)).min(height);
    let bar = Rect::new(0, height - bar_height, width, bar_height);
    let body = Rect::new(0, 0, width, height - bar_height);
    let wide = is_wide(model);
    let side_open = side_visible(model);
    let (mut main, side) = if wide && side_open {
        let x = width - SIDE_WIDTH;
        (
            Rect::new(0, 0, x - 2, body.height),
            Some(Rect::new(x, 0, SIDE_WIDTH, body.height)),
        )
    } else {
        (body, side_open.then_some(body))
    };

    let active = crate::center::focused(model).is_some();
    let center =
        if (width >= 128 || (active && width >= 112)) && (active || model.overlay.is_none()) {
            main.x += 33;
            main.width -= 33;
            Some(Rect::new(0, 0, 32, body.height))
        } else if active {
            Some(Rect::new(0, 0, width.min(44), body.height))
        } else {
            None
        };

    let tabs = if side_open && !wide {
        Vec::new()
    } else {
        crate::tabs::layout(model, data, &mut main)
    };
    let (composer_height, pad) = composer_size(model, main);

    let transcript_box = Rect::new(main.x, main.y, main.width, main.height - composer_height);
    let composer_box = Rect::new(
        main.x,
        main.y + transcript_box.height,
        main.width,
        composer_height,
    );

    let (overlay, overlay_rows) = match &model.overlay {
        None => (None, Rect::default()),
        _ if active => (None, Rect::default()),
        Some(Overlay::Picker(_)) => {
            let rows = n16(picker_rows(model, data).len());
            let box_ = centered(body, 64, rows + 3);
            let inner = Rect::new(
                box_.x + 1,
                box_.y + 2,
                box_.width.saturating_sub(2),
                box_.height.saturating_sub(3),
            );
            (Some(box_), inner)
        }
        Some(Overlay::Task { card, .. }) => {
            let rows = crate::tasks::card(model, data, *card)
                .map_or(2, |c| crate::side::menu(model, &c, 0).len());
            let (box_, inner) = inside(centered(body, 48, n16(rows) + 2));
            (
                box_,
                Rect::new(
                    inner.x + 1,
                    inner.y,
                    inner.width.saturating_sub(2),
                    inner.height,
                ),
            )
        }
        Some(overlay) => detail_area(body, overlay),
    };
    let mut transcript = conversation_panel(model.look).inner(transcript_box);
    crate::leader::reserve(model, data, &mut transcript);
    Layout {
        tabs,
        center,
        transcript,
        transcript_box,
        composer: Block::new().padding(pad).inner(composer_box),
        composer_box,
        side,
        side_overlay: side.is_some() && !wide,
        bar,
        bar_targets: targets
            .into_iter()
            .filter(|(r, _)| r.y < bar_height)
            .map(|(r, a)| (Rect::new(r.x, r.y + bar.y, r.width, 1), a))
            .collect(),
        overlay,
        overlay_rows,
    }
}

fn detail_area(body: Rect, overlay: &Overlay) -> (Option<Rect>, Rect) {
    let height = if let Overlay::Output { body: output, .. } = overlay {
        let width = centered(body, 72, body.height).width.saturating_sub(2);
        n16(output.lines(width).len()).saturating_add(2)
    } else {
        body.height
    };
    inside(centered(body, 72, height))
}

/// A box and the rows inside its lines.
fn inside(box_: Rect) -> (Option<Rect>, Rect) {
    let inner = Rect::new(
        box_.x + 1,
        box_.y + 1,
        box_.width.saturating_sub(2),
        box_.height.saturating_sub(2),
    );
    (Some(box_), inner)
}

/// A box at most `width` by `height`, centered in `area` with a margin.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width
        .min(area.width.saturating_sub(2))
        .max(area.width.min(10));
    let h = height
        .min(area.height.saturating_sub(2))
        .max(area.height.min(4));
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// One tap target of the options bar.
pub struct BarEntry {
    pub key: String,
    pub label: String,
    pub action: Action,
}

fn read_only(data: &Data) -> bool {
    matches!(data.status, Status::Connected { .. }) && !crate::contacts::operator(data.status)
}

fn prompt_mark(model: &Model) -> &'static str {
    if model.look.ascii { "> " } else { "› " }
}

/// The options bar for the current context: the open request's answers
/// first, then every action of the focused context with a label.
pub fn bar_entries(model: &Model, data: &Data) -> Vec<BarEntry> {
    let mut entries = all_entries(model, data);
    entries.retain(|e| text_width(&e.key) + 1 + text_width(&e.label) <= model.size.0);
    entries
}

fn all_entries(model: &Model, data: &Data) -> Vec<BarEntry> {
    if model.panes || model.slash.is_some() {
        return vec![BarEntry {
            key: "Esc".into(),
            label: "cancel".into(),
            action: Action::Cancel,
        }];
    }
    let mut entries = Vec::new();
    if !read_only(data)
        && model.overlay.is_none()
        && let Some(thread) = data.mirror(model).and_then(|m| m.stream.thread())
        && let Some(request) = transcript::open_request(thread)
        && !model.submissions.contains_key(&(thread.id(), request.id()))
    {
        for (n, label) in transcript::choices(request.details())
            .iter()
            .enumerate()
            .take(9)
        {
            entries.push(BarEntry {
                key: (n + 1).to_string(),
                label: clip(label, BAR_LABEL.min(model.size.0 / 3).max(8)),
                action: Action::Answer(n),
            });
        }
    }
    let live = contexts(model, data);
    let selected = crate::center::selected_thread(model, data).is_some();
    for context in &live {
        for spec in ACTIONS.iter().filter(|s| s.context == *context) {
            let Some(label) = spec.bar else { continue };
            if *context == Context::Approval
                && !crate::approval::available(model, data, spec.action)
            {
                continue;
            }
            let label = if spec.action == Action::Contacts && model.in_contacts() {
                "sessions"
            } else {
                label
            };
            if *context == Context::Side
                && data.live_shell().is_none()
                && matches!(spec.action, Action::Choose | Action::Details | Action::Chat)
            {
                continue;
            }
            if entries.iter().any(|e| e.action == spec.action)
                || (spec.action == Action::Interrupt
                    && !crate::commands::allowed(model, data, spec.action))
                || (spec.action == Action::ToggleSide && model.screen == Screen::Empty)
                || (spec.action == Action::InspectOutput && !crate::output::available(model, data))
                || (spec.action == Action::FetchOutput
                    && matches!(
                        model.overlay,
                        Some(Overlay::Output {
                            body: crate::OutputBody::Loading | crate::OutputBody::Text(_),
                            ..
                        })
                    ))
                || (spec.action == Action::ToggleOutput
                    && !data.mirror(model).is_some_and(transcript::has_output))
                || (spec.action == Action::Compose && model.draft_key().is_none())
                || (matches!(spec.action, Action::Compose | Action::Send) && read_only(data))
                || (spec.action == Action::WriteContact && !crate::contacts::can_write(model, data))
                || (spec.action == Action::NewTab && !selected)
                || (matches!(spec.action, Action::Split(_))
                    && !(selected && model.host == Host::Rex))
                || matches!(spec.action, Action::Tool(kind) if !crate::tools::available(model, data, kind))
            {
                continue;
            }
            entries.push(BarEntry {
                key: action::first_key(spec.keys),
                label: if spec.action == Action::FetchOutput
                    && matches!(
                        model.overlay,
                        Some(Overlay::Output {
                            body: crate::OutputBody::Failed(_),
                            ..
                        })
                    ) {
                    "retry".to_owned()
                } else if spec.action == Action::ToggleOutput && model.output_expanded() {
                    "fold".to_owned()
                } else {
                    label.to_owned()
                },
                action: spec.action,
            });
        }
    }
    entries
}

pub fn turn_in_flight(model: &Model, data: &Data) -> bool {
    data.mirror(model)
        .and_then(|m| m.stream.thread())
        .and_then(|t| t.in_flight_turn())
        .is_some()
}

/// Places entries left to right, wrapping to new lines. Returns the line
/// count and each entry's cell range, with `y` counted from the bar's top.
fn place_bar(entries: &[BarEntry], width: u16) -> (usize, Vec<(Rect, Action)>) {
    let mut targets = Vec::new();
    let (mut x, mut y) = (0u16, 0u16);
    for entry in entries {
        let w = text_width(&entry.key) + 1 + text_width(&entry.label);
        if x > 0 && x + w > width {
            x = 0;
            y += 1;
        }
        targets.push((Rect::new(x, y, w, 1), entry.action));
        x += w + 2;
    }
    (usize::from(y) + 1, targets)
}

/// A count as a terminal dimension, saturating.
fn n16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

pub fn text_width(text: &str) -> u16 {
    text.chars()
        .filter_map(UnicodeWidthChar::width)
        .sum::<usize>()
        .try_into()
        .unwrap_or(u16::MAX)
}

/// What a picker row opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Contact(Option<crate::contacts::Target>),
    Thread(ThreadId),
    New(String),
    Model(String),
    /// A command of the palette: an action of the table, in its context.
    Run(Context, Action),
    /// A file to open in a tool, relative to the thread's folder.
    File(ToolKind, String),
}

pub struct PickerRow {
    pub label: String,
    pub detail: String,
    pub pick: Pick,
}

/// The picker's rows for its query: sessions with a decision waiting, a
/// new session here, the other sessions by last activity, a new session
/// in each other project, and one in a folder typed as the query.
pub fn picker_rows(model: &Model, data: &Data) -> Vec<PickerRow> {
    match &model.overlay {
        Some(Overlay::Picker(p)) if p.list == List::Model => {
            let label = if p.query.is_empty() {
                "Use project default"
            } else if p.query.parse::<botd_client::SessionModel>().is_ok() {
                "Use for this session"
            } else {
                "Enter profile/model"
            };
            vec![PickerRow {
                label: label.into(),
                detail: "Esc cancels".into(),
                pick: Pick::Model(p.query.clone()),
            }]
        }
        Some(Overlay::Picker(p)) if p.list == List::Contacts => {
            crate::contacts::rows(model, data, &p.query)
        }
        Some(Overlay::Picker(p)) if p.list == List::Commands => {
            crate::commands::rows(model, data, &p.query)
        }
        Some(Overlay::Picker(p)) if let List::Files(kind) = p.list => {
            file_rows(model, data, kind, &p.query)
        }
        _ => crate::center::rows(model, data),
    }
}

/// The picker's rows for a tool that opens a file or a link: the thread's
/// changed files or its links that match the query, then the query itself.
fn file_rows(model: &Model, data: &Data, kind: ToolKind, query: &str) -> Vec<PickerRow> {
    let query = query.trim();
    let lower = query.to_lowercase();
    let (files, found, typed) = if kind == ToolKind::Browser {
        (
            crate::tools::links(model, data),
            "in this thread",
            "open this address",
        )
    } else {
        (
            crate::tools::changed_files(model, data),
            "changed in this thread",
            "open this path",
        )
    };
    let mut rows: Vec<PickerRow> = files
        .iter()
        .filter(|f| f.to_lowercase().contains(&lower))
        .map(|f| PickerRow {
            label: f.clone(),
            detail: found.to_owned(),
            pick: Pick::File(kind, f.clone()),
        })
        .collect();
    if !query.is_empty() && !files.iter().any(|f| f == query) {
        rows.push(PickerRow {
            label: query.to_owned(),
            detail: typed.to_owned(),
            pick: Pick::File(kind, query.to_owned()),
        });
    }
    rows
}

pub(crate) fn folder_name(root: &str) -> String {
    std::path::Path::new(root)
        .file_name()
        .map_or_else(|| root.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// One row of the composer: the byte offset of its first character and
/// its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    pub text: String,
}

/// The composer's text broken into rows of at most `width` columns, and
/// the row and column of the byte offset `cursor`.
pub fn composer_wrap(text: &str, cursor: usize, width: usize) -> (Vec<Row>, (usize, usize)) {
    let width = width.max(1);
    let mut rows = vec![Row {
        start: 0,
        text: String::new(),
    }];
    let mut col = 0;
    let mut at = (0, 0);
    for (i, c) in text.char_indices() {
        if i == cursor {
            at = (rows.len() - 1, col);
        }
        if c == '\n' {
            rows.push(Row {
                start: i + 1,
                text: String::new(),
            });
            col = 0;
            continue;
        }
        let w = c.width().unwrap_or(0);
        if col + w > width {
            rows.push(Row {
                start: i,
                text: String::new(),
            });
            col = 0;
            if i == cursor {
                at = (rows.len() - 1, 0);
            }
        }
        rows.last_mut().expect("never empty").text.push(c);
        col += w;
    }
    if cursor >= text.len() {
        if col >= width {
            rows.push(Row {
                start: text.len(),
                text: String::new(),
            });
            col = 0;
        }
        at = (rows.len() - 1, col);
    }
    (rows, at)
}

fn conversation_rows(
    model: &Model,
    data: &Data,
    mirror: &botd_client::ThreadMirror,
    width: u16,
) -> transcript::Out {
    let name = data
        .shell()
        .and_then(|shell| {
            let id = mirror.stream.id();
            shell
                .thread(id)
                .and_then(|t| t.bot)
                .and_then(|id| shell.bot(id))
                .or_else(|| shell.bots.iter().find(|b| b.standing_thread == Some(id)))
        })
        .map(|b| crate::contacts::clean(&b.name))
        .filter(|s| !s.trim().is_empty());
    transcript::lines(mirror, width, name.as_deref().unwrap_or("agent"), model)
}

/// The transcript's lines for the main pane's width.
pub fn transcript_lines(model: &Model, data: &Data, width: u16) -> Vec<Line<'static>> {
    match &model.screen {
        Screen::Empty => vec![
            Line::styled("No session open.", dim()),
            Line::styled("Press p or space, or tap sessions below,", dim()),
            Line::styled("to start or switch to one.", dim()),
        ],
        Screen::Draft { root } => {
            let starting = model.pending_starts.get(root);
            let mut lines = vec![Line::styled(format!("A new session in {root}."), dim())];
            let choice = starting
                .or_else(|| model.draft())
                .and_then(|d| d.selection.as_deref())
                .unwrap_or("project default");
            let hint = if starting.is_none()
                && crate::commands::allowed(model, data, Action::SessionModel)
            {
                " · Ctrl+X M"
            } else {
                ""
            };
            for row in
                transcript::wrap(&format!("Model: {choice}{hint}"), usize::from(width.max(1)))
            {
                lines.push(Line::styled(row, theme::accent()));
            }
            match starting.map(|d| d.text.trim()) {
                Some(prompt) => {
                    lines.push(Line::default());
                    for (n, row) in transcript::wrap(prompt, usize::from(width.saturating_sub(2)))
                        .into_iter()
                        .enumerate()
                    {
                        let prefix = if n == 0 { prompt_mark(model) } else { "  " };
                        lines.push(Line::styled(format!("{prefix}{row}"), bold()));
                    }
                    lines.push(Line::default());
                    lines.push(Line::styled("starting the session…", dim()));
                }
                None => lines.push(Line::styled(
                    "Write the first message below and press enter.",
                    dim(),
                )),
            }
            lines
        }
        Screen::Thread(_) => {
            if let Some(mirror) = data.mirror(model) {
                if let Some(contact) = &model.directory.opened
                    && model.thread() == Some(contact.thread)
                    && data.status == &contact.status
                    && data.thread.is_some_and(|v| v.sync == SyncState::Live)
                    && mirror.stream.thread().is_some_and(|t| t.turns().is_empty())
                {
                    let greeting = if crate::contacts::operator(data.status) {
                        format!(
                            "Say hello to {}.",
                            crate::contacts::clean(contact.entry.name.as_str())
                        )
                    } else {
                        "No messages yet.".to_owned()
                    };
                    return vec![Line::styled(clip(&greeting, width), bold())];
                }
                return conversation_rows(model, data, mirror, width).lines;
            }
            let text = match data.thread.map(|v| &v.sync) {
                Some(SyncState::Failed(_)) => "Thread unavailable".to_owned(),
                _ => "Loading…".to_owned(),
            };
            vec![Line::styled(text, dim())]
        }
    }
}

/// The transcript's longest scroll for its height.
pub fn max_scroll(model: &Model, data: &Data, layout: &Layout) -> u16 {
    n16(transcript_lines(model, data, layout.transcript.width).len())
        .saturating_sub(layout.transcript.height)
}

/// Whether a spinner on screen needs its next frame: a working task in
/// the task pane or the task menu. Nothing else animates.
pub fn animating(model: &Model, data: &Data) -> bool {
    let shown = side_visible(model) || matches!(model.overlay, Some(Overlay::Task { .. }));
    shown && crate::tasks::working(&crate::tasks::cards(model, data))
}

pub fn render(frame: &mut Frame, model: &Model, data: &Data) {
    paint(frame, model, data, false);
}

/// Produce the ordinary frame and at most one placement for the runtime.
/// Only a live mirror can claim a slot.
pub(crate) fn paint(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    graphics: bool,
) -> (Option<Slot>, Option<crate::center::Targets>) {
    let graphics = graphics
        && data.shell.sync == SyncState::Live
        && matches!(data.status, Status::Connected { .. })
        && (frame.area().width, frame.area().height) == model.size;
    let mut slot = None;
    let layout = layout(model, data);
    if !layout.side_overlay {
        crate::tabs::draw(frame, model, data, &layout.tabs);
        slot = conversation(
            frame,
            model,
            data,
            &layout,
            graphics
                && model.overlay.is_none()
                && data.thread.is_some_and(|t| t.sync == SyncState::Live)
                && data.mirror(model).is_some(),
        );
    }
    let targets = navigation(frame, model, data, &layout);
    bar(frame, model, data, &layout);
    match &model.overlay {
        Some(Overlay::Picker(picker)) => {
            if let Some(area) = layout.overlay {
                slot = picker_box(
                    frame,
                    model,
                    data,
                    picker,
                    area,
                    layout.overlay_rows,
                    graphics,
                );
            }
        }
        Some(Overlay::Approval { .. }) => crate::approval::draw(frame, model, data, &layout),
        Some(Overlay::Review { .. }) => crate::review::draw(frame, model, data, &layout),
        Some(Overlay::Help { scroll }) => {
            if let Some(area) = layout.overlay {
                help_box(frame, model.look, *scroll, area, layout.overlay_rows);
            }
        }
        Some(Overlay::Task { card, selected }) => {
            if let Some(area) = layout.overlay {
                crate::side::draw_menu(
                    frame,
                    model,
                    data,
                    (*card, *selected),
                    (area, layout.overlay_rows),
                );
            }
        }
        Some(Overlay::Output {
            request,
            body,
            scroll,
        }) => {
            if let Some(area) = layout.overlay
                && let Some(heading) = crate::output::title(model, data, *request)
            {
                let inner = layout.overlay_rows;
                let title = clip(&heading, area.width.saturating_sub(4));
                frame.render_widget(Clear, area);
                frame.render_widget(
                    pane(model.look)
                        .border_style(theme::focused_border())
                        .title(Span::styled(format!(" {title} "), theme::tool())),
                    area,
                );
                let lines = body.lines(inner.width);
                let start =
                    usize::from(*scroll).min(lines.len().saturating_sub(usize::from(inner.height)));
                let rows: Vec<_> = lines
                    .into_iter()
                    .skip(start)
                    .take(usize::from(inner.height))
                    .map(Line::from)
                    .collect();
                frame.render_widget(Paragraph::new(rows), inner);
            }
        }
        Some(Overlay::Details { target, scroll }) => {
            if let Some(area) = layout.overlay {
                crate::side::draw_details(
                    frame,
                    model,
                    data,
                    (*target, *scroll),
                    (area, layout.overlay_rows),
                );
            }
        }
        None => {}
    }
    crate::leader::draw(frame, model, data, &layout);
    if !model.look.color {
        theme::strip_colors(frame.buffer_mut());
    }
    (slot, targets)
}

/// The pane keys go to, if no overlay covers it.
pub fn focused(model: &Model) -> Option<Focus> {
    model.overlay.is_none().then_some(model.focus)
}

/// The edge of a pane: the accent when it has focus, quiet otherwise,
/// and the prefix's color while the pane prefix waits for a key.
pub fn edge(model: &Model, has_focus: bool) -> Style {
    match (has_focus, model.panes) {
        (true, true) => Badge::Pane
            .style()
            .remove_modifier(ratatui::style::Modifier::REVERSED),
        (true, false) => theme::focused_border(),
        (false, _) => theme::quiet_border(),
    }
}

/// The session's title, its project, and its state with the state's style.
fn heading(model: &Model, data: &Data) -> (String, String, String, Style) {
    let shell = data.shell();
    let (title, project) = match &model.screen {
        Screen::Empty => ("botui".to_owned(), String::new()),
        Screen::Draft { root } => ("New session".to_owned(), folder_name(root)),
        Screen::Thread(id) => {
            let summary = shell.and_then(|s| s.thread(*id));
            let title = match (
                model.host_name.as_deref(),
                shell.and_then(|s| s.bots.iter().find(|b| b.standing_thread == Some(*id))),
            ) {
                (Some(host), Some(bot)) => format!(
                    "{} {} {}",
                    crate::contacts::clean(host),
                    if model.look.ascii { "-" } else { "·" },
                    crate::contacts::clean(&bot.name)
                ),
                _ => summary.map_or_else(|| "Session".to_owned(), |t| t.title.clone()),
            };
            let title = model
                .directory
                .opened
                .as_ref()
                .filter(|o| o.thread == *id)
                .map_or(title, |o| o.address.to_string());
            let project = summary
                .and_then(|t| shell.and_then(|s| s.project(t.project)))
                .map_or_else(String::new, |p| p.title.clone());
            (title, project)
        }
    };
    let (state, style) = match data.status {
        Status::Connecting => ("connecting", theme::working()),
        Status::Disconnected { .. } => ("offline", theme::error()),
        Status::Connected {
            role: botd_client::protocol::Role::Observer,
            ..
        } => ("read only", dim()),
        Status::Connected { .. } => match model.thread().and_then(|id| shell?.thread(id)) {
            Some(t) if t.open_decisions > 0 => ("waiting on you", theme::attention()),
            Some(t) => match t.status {
                ThreadStatus::Running => ("working", theme::working()),
                ThreadStatus::Waiting => ("waiting", theme::working()),
                ThreadStatus::Idle => ("idle", dim()),
                ThreadStatus::Unknown => ("unknown", dim()),
            },
            None => ("", dim()),
        },
    };
    (title, project, state.to_owned(), style)
}

fn visible_rows(model: &Model, area: Rect, len: usize) -> (usize, usize) {
    let scroll = usize::from(model.scroll.min(n16(len).saturating_sub(area.height)));
    let end = len.saturating_sub(scroll);
    (end.saturating_sub(usize::from(area.height)), end)
}

/// Hit-test the same wrapped rows as the transcript, never the text of a message.
pub fn omitted_at(
    model: &Model,
    data: &Data,
    area: Rect,
    y: u16,
) -> Option<botd_client::domain::ItemId> {
    let mirror = data.mirror(model)?;
    if mirror.elided.is_empty() {
        return None;
    }
    let out = conversation_rows(model, data, mirror, area.width);
    let (start, end) = visible_rows(model, area, out.lines.len());
    let at = start + usize::from(y.checked_sub(area.y)?);
    out.omitted
        .into_iter()
        .find_map(|(rows, id)| (at < end && rows.contains(&at)).then_some(id))
}

fn conversation(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    layout: &Layout,
    graphics: bool,
) -> Option<Slot> {
    let area = layout.transcript_box;
    let notice = model.visible_notice(data);
    let avatar = if area.width >= 26 && area.height > 0 && notice.is_none() && !model.panes {
        model.thread().and_then(|thread| {
            let bot = crate::contacts::visible(model, data)
                .iter()
                .find(|entry| entry.standing_thread == Some(thread))?;
            let x = area.x;
            let slot = Icon::select(bot, graphics).map(|icon| Slot {
                bot: bot.id,
                icon,
                thread,
                at: Position::new(x, area.y),
            });
            Some((slot, bot.name.as_str()))
        })
    } else {
        None
    };
    let has_focus = focused(model) == Some(Focus::Transcript);
    let room = area
        .width
        .saturating_sub(if avatar.is_some() { 6 } else { 4 });
    let (title, project, state, state_style) = heading(model, data);
    let mut left = if let Some(notice) = notice {
        vec![Span::styled(
            format!(" {} ", clip(notice, room)),
            theme::error().add_modifier(ratatui::style::Modifier::BOLD),
        )]
    } else {
        let title_style = if has_focus {
            theme::accent().add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            bold()
        };
        let mut spans = vec![Span::styled(
            format!(" {} ", clip(&title, room)),
            title_style,
        )];
        if !project.is_empty()
            && text_width(&title)
                .saturating_add(text_width(&project))
                .saturating_add(3)
                <= room
        {
            spans.push(Span::styled(
                format!("{} {project} ", if model.look.ascii { "-" } else { "·" }),
                dim(),
            ));
        }
        spans
    };
    if let Some((slot, name)) = &avatar {
        left.insert(
            0,
            if slot.is_some() {
                Span::raw("  ")
            } else {
                Span::styled(avatar::initials(name), reversed())
            },
        );
    }
    if has_focus
        && model.panes
        && let Some(badge) = Badge::Pane.fit(area.width)
    {
        left.insert(0, badge);
    }
    let used: u16 = left.iter().map(|s| text_width(&s.content)).sum();
    let mut block = conversation_panel(model.look)
        .border_style(edge(model, has_focus))
        .title_top(Line::from(left));
    if notice.is_none()
        && !state.is_empty()
        && used + text_width(&state) + 6 <= layout.transcript_box.width
    {
        block = block
            .title_top(Line::from(Span::styled(format!(" {state} "), state_style)).right_aligned());
    }
    frame.render_widget(block, layout.transcript_box);

    let mut area = layout.transcript;
    if model.slash.is_some() && model.seen_request.is_some() {
        area.height -= crate::commands::palette_height(area.height);
    }
    let lines = transcript_lines(model, data, area.width);
    let (start, end) = visible_rows(model, area, lines.len());
    let scroll = lines.len() - end;
    let shown: Vec<Line> = lines[start..end].to_vec();
    frame.render_widget(Paragraph::new(shown), area);
    if scroll > 0 && area.height > 0 {
        let note = format!(" ↓ {scroll} more ");
        let w = text_width(&note);
        if w <= area.width {
            let at = Rect::new(area.x + area.width - w, area.y + area.height - 1, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(note, reversed())), at);
        }
    }
    composer(frame, model, data, layout);
    crate::commands::draw(frame, model, data, layout);
    avatar.and_then(|(slot, _)| slot)
}

/// What the keys typed so far wait on, as vim's showcmd: a count, an
/// operator, or a prefix such as `g`.
fn pending_keys(model: &Model) -> String {
    let mut keys = String::new();
    if let Some((operator, count)) = model.vim.operator {
        if count > 1 {
            keys.push_str(&count.to_string());
        }
        keys.push(match operator {
            crate::action::Operator::Delete => 'd',
            crate::action::Operator::Change => 'c',
            crate::action::Operator::Yank => 'y',
        });
    }
    if let Some(count) = model.vim.count {
        keys.push_str(&count.to_string());
    }
    if let Some(c) = model.vim.pending {
        keys.push(c);
    }
    keys
}

/// The agent's question the composer answers, with its numbered options.
fn answering(model: &Model, data: &Data) -> Option<String> {
    let question = model
        .answering
        .and_then(|d| crate::update::open_question(data, d))
        .filter(|d| model.thread() == Some(d.thread))?;
    let options = question
        .options
        .iter()
        .enumerate()
        .map(|(n, o)| format!("{} {o}", n + 1))
        .collect::<Vec<_>>()
        .join(" · ");
    Some(if options.is_empty() {
        format!("? {}", question.question)
    } else {
        format!("? {}  {options}", question.question)
    })
}

fn composer_hint(model: &Model, data: &Data) -> Line<'static> {
    let hint = if read_only(data) {
        "read only"
    } else {
        "press i to write"
    };
    Line::from(vec![
        Span::styled(prompt_mark(model), bold()),
        Span::styled(hint, dim()),
    ])
}

fn mode_line(frame: &mut Frame, model: &Model, area: Rect, mode: Mode) {
    let badge = if model.panes {
        Badge::Pane
    } else {
        match mode {
            Mode::Insert => Badge::Insert,
            Mode::Normal if model.vim.operator.is_some() => Badge::Pending,
            Mode::Normal => Badge::Normal,
            Mode::Visual { lines: false, .. } => Badge::Visual,
            Mode::Visual { lines: true, .. } => Badge::VisualLine,
        }
    };
    let label = badge.label();
    let width = text_width(label);
    if width > area.width {
        return;
    }
    // Both edge cells are part of the chip, including the final column.
    let y = area.bottom() - 1;
    let x = area.right() - width;
    frame.render_widget(
        Span::styled(
            label,
            if model.look.color {
                bold()
                    .bg(ratatui::style::Color::DarkGray)
                    .fg(ratatui::style::Color::White)
            } else {
                theme::reversed().patch(bold())
            },
        ),
        Rect::new(x, y, width, 1),
    );
    let keys = pending_keys(model);
    if !keys.is_empty() && text_width(&keys) + 2 <= x - area.x {
        frame.render_widget(
            Span::styled(keys, bold()),
            Rect::new(area.x + 1, y, x - area.x - 2, 1),
        );
    }
}

fn composer(frame: &mut Frame, model: &Model, data: &Data, layout: &Layout) {
    let area = layout.composer_box;
    if area.height == 0 {
        return;
    }
    let mode = match focused(model) {
        Some(Focus::Composer(mode)) => Some(mode),
        _ => None,
    };
    frame.render_widget(Block::new().style(model.look.input()), area);
    let text_area = layout.composer;
    if text_area.top() > area.top() {
        let top = Rect::new(area.x, area.y, area.width, 1);
        if let Some(words) = answering(model, data) {
            frame.render_widget(
                Line::styled(
                    format!(" {}", clip(&words, area.width.saturating_sub(2))),
                    theme::attention(),
                ),
                top,
            );
        } else if !model.look.color {
            frame.render_widget(section_rule(model.look, area.width), top);
        }
    }
    if let Some(mode) = mode
        && text_area.bottom() < area.bottom()
    {
        mode_line(frame, model, area, mode);
    }
    let height = usize::from(text_area.height);
    if height == 0 || text_area.width == 0 {
        return;
    }
    let draft = model.draft().cloned().unwrap_or_default();
    let width = usize::from(text_area.width.saturating_sub(2));
    let (rows, (row, col)) = composer_wrap(&draft.text, draft.cursor, width);
    let first = (row + 1).saturating_sub(height);
    let selected = match mode {
        Some(Mode::Visual { anchor, lines }) => {
            Some(selection(&draft.text, anchor, draft.cursor, lines))
        }
        _ => None,
    };
    let text_style = if mode.is_some() { Style::new() } else { dim() };
    let prompt = if mode.is_some() {
        theme::user()
    } else {
        bold()
    };
    let mut lines = Vec::new();
    for (n, row) in rows.iter().enumerate().skip(first).take(height) {
        let prefix = if n == 0 { prompt_mark(model) } else { "  " };
        let mut spans = vec![Span::styled(prefix, prompt)];
        match selected {
            Some(span) => {
                let mut at = row.start;
                for c in row.text.chars() {
                    let inside =
                        at >= span.start && at < span.end.max(span.start + usize::from(span.lines));
                    let style = if inside {
                        theme::selection()
                    } else {
                        text_style
                    };
                    spans.push(Span::styled(c.to_string(), style));
                    at += c.len_utf8();
                }
            }
            None => spans.push(Span::styled(row.text.clone(), text_style)),
        }
        lines.push(Line::from(spans));
    }
    if draft.text.is_empty() && mode.is_none() {
        lines = vec![composer_hint(model, data)];
    }
    frame.render_widget(Paragraph::new(lines), text_area);
    if let Some(mode) = mode {
        let x = text_area.x + 2 + u16::try_from(col).unwrap_or(0);
        let y = text_area.y + u16::try_from(row - first).unwrap_or(0);
        if mode == Mode::Insert {
            frame.set_cursor_position(Position::new(x, y));
        } else if text_area.contains(Position::new(x, y))
            && let Some(cell) = frame.buffer_mut().cell_mut(Position::new(x, y))
        {
            cell.set_style(reversed());
        }
    }
}

pub fn clip(text: &str, width: u16) -> String {
    let width = usize::from(width);
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            out.pop();
            out.push('…');
            return out;
        }
        out.push(c);
        used += w;
    }
    out
}

fn bar(frame: &mut Frame, model: &Model, data: &Data, layout: &Layout) {
    frame.render_widget(Clear, layout.bar);
    if model.slash.is_some() {
        frame.render_widget(
            Paragraph::new(if layout.bar.width >= 38 {
                "Up/Down select  Esc cancel  ^V literal"
            } else if layout.bar.width >= 22 {
                "Esc cancel  ^V literal"
            } else if layout.bar.width >= 10 {
                "Esc cancel"
            } else {
                ""
            }),
            layout.bar,
        );
        return;
    }
    let entries = bar_entries(model, data);
    for ((rect, _), entry) in layout.bar_targets.iter().zip(&entries) {
        let line = Line::from(vec![
            Span::styled(
                entry.key.clone(),
                theme::accent().add_modifier(ratatui::style::Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::raw(entry.label.clone()),
        ]);
        frame.render_widget(Paragraph::new(line), *rect);
    }
}

// Picker input is append-only. Keep the cursor and the part being
// edited visible even for a long profile or provider-qualified model.
fn query_tail(text: &str, width: u16) -> String {
    if text_width(text) <= width {
        return text.into();
    }
    let mut room = usize::from(width.saturating_sub(1));
    let mut start = text.len();
    for (at, c) in text.char_indices().rev() {
        let Some(remaining) = room.checked_sub(c.width().unwrap_or(0)) else {
            break;
        };
        start = at;
        room = remaining;
    }
    format!("…{}", &text[start..])
}

fn picker_box(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    picker: &crate::model::Picker,
    area: Rect,
    rows_area: Rect,
    graphics: bool,
) -> Option<Slot> {
    frame.render_widget(Clear, area);
    let block = pane(model.look)
        .border_style(theme::focused_border())
        .title(Span::styled(
            match picker.list {
                List::Sessions => " Sessions ",
                List::Contacts
                    if model.directory.refresh && matches!(model.directory.rows, Some(Ok(_))) =>
                {
                    " Contacts · cached · updating "
                }
                List::Contacts => " Contacts · bot@server ",
                List::Commands => " Commands ",
                List::Model => " Model · profile/model ",
                List::Files(ToolKind::Browser) => " Links ",
                List::Files(_) => " Files ",
            },
            theme::accent().add_modifier(ratatui::style::Modifier::BOLD),
        ));
    frame.render_widget(block, area);
    let query_area = Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(2), 1);
    let visible = query_tail(&picker.query, query_area.width.saturating_sub(3));
    let cursor_x = query_area
        .x
        .saturating_add(2)
        .saturating_add(text_width(&visible));
    let query = Line::from(vec![
        Span::styled(prompt_mark(model), theme::user()),
        Span::raw(visible),
    ]);
    frame.render_widget(Paragraph::new(query), query_area);
    frame.set_cursor_position(Position::new(
        cursor_x.min(query_area.right().saturating_sub(1)),
        query_area.y,
    ));
    let mut rows = picker_rows(model, data);
    let slot = if rows_area.width >= 20 {
        decorate_rows(
            picker,
            rows_area,
            &mut rows,
            crate::contacts::visible(model, data),
            graphics,
        )
    } else {
        None
    };
    draw_rows(frame, picker, rows_area, &rows);
    slot
}

fn decorate_rows(
    picker: &crate::model::Picker,
    area: Rect,
    rows: &mut [PickerRow],
    entries: &[crate::contacts::Entry],
    graphics: bool,
) -> Option<Slot> {
    if entries.is_empty() {
        return None;
    }
    let height = usize::from(area.height);
    let first = (picker.selected + 1).saturating_sub(height);
    let mut slot = None;
    for (n, row) in rows.iter_mut().enumerate().skip(first).take(height) {
        // Session labels reserve two ASCII cells for a decision marker.
        // Skip decoration if it would shorten the host or bot address.
        let (thread, offset) = match &row.pick {
            Pick::Thread(id) => (*id, 2u16),
            Pick::Contact(Some(target)) => (target.thread, 0),
            _ => continue,
        };
        if text_width(&row.label).saturating_add(3) > area.width {
            continue;
        }
        let Some(bot) = entries.iter().find(|e| e.standing_thread == Some(thread)) else {
            continue;
        };
        let Some((flag, label)) = row.label.split_at_checked(usize::from(offset)) else {
            continue;
        };
        let mark = if let Some(icon) = Icon::select(bot, n == picker.selected && graphics) {
            slot = Some(Slot {
                icon,
                bot: bot.id,
                thread,
                at: Position::new(area.x + offset, area.y + n16(n - first)),
            });
            "  ".to_owned()
        } else {
            avatar::initials(bot.name.as_str())
        };
        row.label = format!("{flag}{mark} {label}");
    }
    slot
}

pub(crate) fn draw_rows(
    frame: &mut Frame,
    picker: &crate::model::Picker,
    rows_area: Rect,
    rows: &[PickerRow],
) {
    let height = usize::from(rows_area.height);
    let first = (picker.selected + 1).saturating_sub(height);
    let mut lines = Vec::new();
    for (n, row) in rows.iter().enumerate().skip(first).take(height) {
        let mut text = row.label.clone();
        let room = usize::from(rows_area.width).saturating_sub(text.chars().count() + 2);
        if room > 4 {
            text.push_str("  ");
            text.push_str(&clip(&row.detail, u16::try_from(room).unwrap_or(0)));
        }
        let text = clip(&text, rows_area.width);
        let style = if n == picker.selected {
            theme::chosen()
        } else if matches!(row.pick, Pick::Contact(None)) {
            dim()
        } else if row.label.starts_with('!') {
            theme::attention()
        } else {
            Style::new()
        };
        lines.push(Line::styled(text, style));
    }
    if rows.is_empty() {
        lines.push(Line::styled("nothing matches", dim()));
    }
    frame.render_widget(Paragraph::new(lines), rows_area);
}

/// The key help: every action of the table, by context, wrapped to
/// `width`. Narrow, each description goes under its keys.
pub fn help_lines(width: u16) -> Vec<Line<'static>> {
    const KEYS: usize = 12;
    let order = Context::ALL;
    let width = usize::from(width);
    let side_by_side = width >= 2 + KEYS + 24;
    let mut lines = Vec::new();
    for context in order {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(
            context.title(),
            theme::accent().add_modifier(ratatui::style::Modifier::BOLD),
        ));
        for spec in ACTIONS.iter().filter(|s| s.context == context) {
            let keys = action::key_label(spec.keys);
            let indent = if side_by_side { 2 + KEYS } else { 4 };
            let mut text = transcript::wrap(spec.description, width.saturating_sub(indent));
            if side_by_side {
                let first = text.remove(0);
                lines.push(Line::from(vec![
                    Span::styled(format!("  {keys:<KEYS$}"), bold()),
                    Span::raw(first),
                ]));
            } else {
                lines.push(Line::styled(format!("  {keys}"), bold()));
            }
            for row in text {
                lines.push(Line::raw(format!("{}{row}", " ".repeat(indent))));
            }
        }
    }
    lines
}

fn help_box(frame: &mut Frame, look: Look, scroll: u16, area: Rect, inner: Rect) {
    frame.render_widget(Clear, area);
    frame.render_widget(
        pane(look)
            .border_style(theme::focused_border())
            .title(Span::styled(
                " Keys ",
                theme::accent().add_modifier(ratatui::style::Modifier::BOLD),
            )),
        area,
    );
    let lines = help_lines(inner.width);
    let skip = usize::from(scroll).min(lines.len().saturating_sub(1));
    frame.render_widget(
        Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()),
        inner,
    );
}

fn navigation(
    frame: &mut Frame,
    model: &Model,
    data: &Data,
    layout: &Layout,
) -> Option<crate::center::Targets> {
    if let Some(side) = layout.side {
        if !layout.side_overlay {
            let rule = model.look.border_set().vertical_left;
            for y in side.rows() {
                frame.buffer_mut()[(side.x - 2, y.y)]
                    .set_symbol(rule)
                    .set_style(theme::quiet_border());
            }
        }
        crate::side::draw(frame, model, data, side);
    }
    layout
        .center
        .map(|area| crate::center::draw(frame, model, data, area))
}
