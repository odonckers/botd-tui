//! The conversation as lines for a given width: each turn's prompt, its
//! items in order, text still streaming, its requests and how it ended.

use std::collections::HashMap;

use botd_client::ThreadMirror;
use botd_client::domain::{
    ApprovalAction, DeltaChannel, FileChangeKind, HarnessContent, Item, ItemContent, ItemId,
    ItemResult, ItemStatus, Request, RequestAnswer, RequestDetails, RequestResolution, Thread,
    TurnId, TurnOutcome, TurnPhase,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthChar;

use crate::model::Submission;
use crate::theme::{self, bold, dim};

/// Wrapped rows reserved for a folded result.
const OUTPUT_LINES: usize = 2;
/// Lines of reasoning shown before it is cut.
const REASONING_LINES: usize = 3;

/// The first open request of the thread: the one answer keys go to.
pub fn open_request(thread: &Thread) -> Option<&Request> {
    thread.requests().iter().find(|r| r.is_open())
}

/// The labels of the answers a request offers to the number keys.
pub fn choices(details: &RequestDetails) -> Vec<&str> {
    match details {
        RequestDetails::Approval { options, .. } => {
            options.iter().map(|o| o.label.as_str()).collect()
        }
        RequestDetails::Question { questions } => match questions.as_slice() {
            [only] => only.options.iter().map(|o| o.label.as_str()).collect(),
            _ => Vec::new(),
        },
    }
}

/// The answer that picking choice `n` gives, when there is one.
pub fn choose(details: &RequestDetails, n: usize) -> Option<RequestAnswer> {
    match details {
        RequestDetails::Approval { options, .. } => options.get(n).map(|o| RequestAnswer::Choose {
            option: o.id.clone(),
        }),
        RequestDetails::Question { questions } => {
            let [only] = questions.as_slice() else {
                return None;
            };
            let option = only.options.get(n)?;
            Some(RequestAnswer::Answers {
                answers: [(
                    only.id.clone(),
                    botd_client::domain::QuestionAnswer {
                        selected: vec![option.id.clone()],
                        text: None,
                    },
                )]
                .into(),
            })
        }
    }
}

/// The answer the composer's text gives, for a question that takes text.
pub fn answer_text(details: &RequestDetails, text: &str) -> Option<RequestAnswer> {
    let RequestDetails::Question { questions } = details else {
        return None;
    };
    let [only] = questions.as_slice() else {
        return None;
    };
    (only.free_text || only.options.is_empty()).then(|| RequestAnswer::Answers {
        answers: [(
            only.id.clone(),
            botd_client::domain::QuestionAnswer {
                selected: Vec::new(),
                text: Some(text.to_owned()),
            },
        )]
        .into(),
    })
}

/// Breaks `text` into lines at most `width` columns wide, at spaces where
/// it can.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        let mut space: Option<usize> = None;
        for c in paragraph.chars() {
            let c = if c == '\t' { ' ' } else { c };
            let w = c.width().unwrap_or(0);
            if used + w > width && !line.is_empty() {
                if c == ' ' {
                    // The space that overflows is the break itself.
                    out.push(std::mem::take(&mut line));
                    used = 0;
                    space = None;
                    continue;
                }
                match space {
                    Some(at) if at > 0 => {
                        let rest = line[at + 1..].to_owned();
                        line.truncate(at);
                        out.push(std::mem::replace(&mut line, rest));
                    }
                    _ => out.push(std::mem::take(&mut line)),
                }
                used = line.chars().filter_map(UnicodeWidthChar::width).sum();
                space = None;
            }
            if c == ' ' {
                space = Some(line.len());
            }
            line.push(c);
            used += w;
        }
        out.push(line);
    }
    out
}

/// Lines out, each with a prefix on its first line and an indent after.
pub struct Out {
    speakers: Vec<(usize, String, String, Style)>,
    // Rows of the active permission prompt that use the byline column too.
    full_width: std::ops::Range<usize>,
    pub omitted: Vec<(std::ops::Range<usize>, ItemId)>,
    expanded: bool,
    ascii: bool,
    width: usize,
    pub lines: Vec<Line<'static>>,
}

impl Out {
    fn request(
        &mut self,
        request: &Request,
        keys: bool,
        pending: Option<Submission>,
        gutter: usize,
        short: bool,
    ) {
        if short && keys && matches!(request.details(), RequestDetails::Approval { .. }) {
            let start = self.lines.len();
            self.width += gutter;
            request_lines(self, request, keys, pending, true);
            self.width -= gutter;
            self.full_width = start..self.lines.len();
        } else {
            request_lines(self, request, keys, pending, false);
        }
    }

    fn message(&mut self, actor: &str, time: String, text: &str, style: Style) {
        self.blank();
        self.speakers
            .push((self.lines.len(), time, actor.to_owned(), style));
        self.text("", text, Style::new());
    }

    // Add the gutter after wrapping. Tools and continuation lines share
    // the body column. On a phone the byline takes a separate row.
    fn align(&mut self, gutter: usize, rule: &str) {
        let mut speakers = std::mem::take(&mut self.speakers).into_iter().peekable();
        let mut extra = Vec::new();
        let mut lines = Vec::new();
        for (n, mut line) in std::mem::take(&mut self.lines).into_iter().enumerate() {
            // Structural gaps are empty lines. Wrapped content, including
            // explicit blank lines within a message, still has spans.
            if line.spans.is_empty() || self.full_width.contains(&n) {
                lines.push(line);
                continue;
            }
            let mut prefix = Vec::new();
            if let Some((_, time, actor, style)) = speakers.next_if(|(i, ..)| *i == n) {
                let width = usize::from(crate::view::text_width(&actor));
                if gutter > 0 || (!time.is_empty() && width + 6 <= self.width) {
                    prefix.push(Span::styled(format!("{time:5} "), dim()));
                }
                if gutter > 0 {
                    prefix.push(Span::raw(" ".repeat(gutter.saturating_sub(9 + width))));
                }
                if width <= self.width || gutter > 0 {
                    prefix.push(Span::styled(actor, style.add_modifier(Modifier::BOLD)));
                }
                if gutter == 0 {
                    extra.push(n);
                    lines.push(Line::from(std::mem::take(&mut prefix)));
                }
            } else if gutter > 0 {
                prefix.push(Span::raw(" ".repeat(gutter - 3)));
            }
            if gutter > 0 {
                prefix.push(Span::styled(format!(" {rule} "), dim()));
                prefix.append(&mut line.spans);
                line.spans = prefix;
            }
            lines.push(line);
        }
        for (range, _) in &mut self.omitted {
            range.start += extra.partition_point(|i| *i < range.start);
            range.end += extra.partition_point(|i| *i < range.end);
        }
        self.lines = lines;
    }

    fn omitted(&mut self, id: ItemId) {
        let start = self.lines.len();
        self.text("  ⎿ ", "output omitted", dim());
        self.omitted.push((start..self.lines.len(), id));
    }

    fn text(&mut self, first: &str, text: &str, style: Style) {
        self.text_styled(first, Style::new(), text, style);
    }

    fn text_styled(&mut self, first: &str, prefix_style: Style, text: &str, style: Style) {
        let indent = first
            .chars()
            .filter_map(UnicodeWidthChar::width)
            .sum::<usize>();
        let rest = " ".repeat(indent);
        for (n, line) in wrap(text, self.width.saturating_sub(indent))
            .into_iter()
            .enumerate()
        {
            let prefix = if n == 0 { first } else { rest.as_str() };
            self.lines.push(Line::from(vec![
                Span::styled(prefix.to_owned(), prefix_style),
                Span::styled(line, style),
            ]));
        }
    }

    /// A tool-like item: its status mark in color, then `name` in the tool
    /// style and `text` wrapped under it.
    fn marked(&mut self, status: ItemStatus, name: &str, text: &str, style: Style) {
        let (mark, mark_style) = mark(status);
        let first = format!("{mark} {name}");
        let indent = first
            .chars()
            .filter_map(UnicodeWidthChar::width)
            .sum::<usize>();
        let rest = " ".repeat(indent);
        for (n, line) in wrap(text, self.width.saturating_sub(indent))
            .into_iter()
            .enumerate()
        {
            let prefix = if n == 0 {
                vec![
                    Span::styled(format!("{mark} "), mark_style),
                    Span::styled(name.to_owned(), theme::tool()),
                ]
            } else {
                vec![Span::raw(rest.clone())]
            };
            let mut spans = prefix;
            spans.push(Span::styled(line, style));
            self.lines.push(Line::from(spans));
        }
    }

    /// At most `max` lines of `text`, the last ones if `tail`, with a note
    /// of how many were left out.
    fn clipped(&mut self, first: &str, text: &str, max: usize, tail: bool) {
        let all: Vec<&str> = text.trim_end().lines().collect();
        let (shown, cut) = if all.len() > max {
            if tail {
                (&all[all.len() - max..], all.len() - max)
            } else {
                (&all[..max], all.len() - max)
            }
        } else {
            (&all[..], 0)
        };
        if tail && cut > 0 {
            self.text("  ", &format!("… {cut} more lines"), dim());
        }
        for (n, line) in shown.iter().enumerate() {
            let prefix = if n == 0 { first } else { "    " };
            self.text(prefix, line, dim());
        }
        if !tail && cut > 0 {
            self.text("    ", &format!("… {cut} more lines"), dim());
        }
    }

    fn output(&mut self, text: &str, tail: bool) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        // Bound work before wrapping, even for a log with no line breaks.
        let limit = self.width * OUTPUT_LINES * 2;
        let preview = if self.expanded {
            text
        } else if tail {
            text.char_indices()
                .rev()
                .nth(limit)
                .map_or(text, |(at, ch)| &text[at + ch.len_utf8()..])
        } else {
            text.char_indices()
                .nth(limit)
                .map_or(text, |(at, _)| &text[..at])
        };
        let safe: String = preview
            .chars()
            .map(|c| match c {
                '\n' | '\t' => c,
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let rows = wrap(&safe, self.width.saturating_sub(4));
        let cut = if self.expanded {
            0
        } else {
            rows.len().saturating_sub(OUTPUT_LINES)
        };
        let (start, end) = if tail {
            (cut, rows.len())
        } else {
            (0, rows.len() - cut)
        };
        for (n, row) in rows[start..end].iter().enumerate() {
            let prefix = if n == 0 { "  ⎿ " } else { "    " };
            self.lines
                .push(Line::styled(format!("{prefix}{row}"), dim()));
        }
        if cut > 0 || preview.len() < text.len() {
            self.text(
                "    ",
                if tail {
                    "… earlier output folded"
                } else {
                    "… more output folded"
                },
                dim(),
            );
        }
    }

    fn blank(&mut self) {
        if self.lines.last().is_some_and(|l| l.width() > 0) {
            self.lines.push(Line::default());
        }
    }
}

/// Whether the conversation contains output the user can inspect.
pub fn has_output(mirror: &ThreadMirror) -> bool {
    mirror
        .streaming
        .iter()
        .any(|s| s.channel == DeltaChannel::CommandOutput)
        || mirror.stream.thread().is_some_and(|thread| {
            thread.items().iter().any(|item| {
                !mirror.elided.contains(&item.id())
                    && crate::tasks::reach(item).is_none()
                    && match item.result() {
                        Some(ItemResult::Command { output, .. }) => !output.is_empty(),
                        Some(ItemResult::Tool { output, .. }) => !output.is_null(),
                        None => false,
                    }
            })
        })
}

// The wire does not timestamp individual replies. botui mints v7 IDs
// for prompts. Their creation time survives replay. Derived IDs have no clock.
fn clock(item: ItemId) -> String {
    let id = item.as_uuid();
    if id.get_version_num() != 7 || id.get_variant() != uuid::Variant::RFC4122 {
        return "--:--".into();
    }
    let minutes = (id.as_u128() >> 80) / 60_000;
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The conversation of `mirror`, wrapped to `width`.
pub fn lines(mirror: &ThreadMirror, width: u16, bot: &str, model: &crate::Model) -> Out {
    let rule = model.look.border_set().vertical_left;
    let byline = crate::view::text_width(bot).saturating_add(9);
    let gutter = if width >= 44 && byline <= width.saturating_sub(28) {
        usize::from((width / 4).clamp(14, 21).max(byline))
    } else {
        0
    };
    let mut out = Out {
        speakers: Vec::new(),
        full_width: 0..0,
        omitted: Vec::new(),
        expanded: model.output_expanded(),
        ascii: rule == "|",
        width: usize::from(width).saturating_sub(gutter).max(8),
        lines: Vec::new(),
    };
    let Some(thread) = mirror.stream.thread() else {
        out.text("", "Waiting for the session…", dim());
        return out;
    };
    let mut items: HashMap<TurnId, Vec<&Item>> = HashMap::new();
    for item in thread.items() {
        items.entry(item.turn()).or_default().push(item);
    }
    let answered_by_keys = open_request(thread).map(Request::id);
    let mut requests: HashMap<TurnId, Vec<&Request>> = HashMap::new();
    for request in thread.requests() {
        requests.entry(request.turn()).or_default().push(request);
    }
    if let Some(first) = thread.turns().first()
        && first.ordinal() > 1
    {
        let earlier = first.ordinal() - 1;
        out.text("", &format!("… {earlier} earlier turns"), dim());
    }
    if thread.turns().is_empty() {
        out.text("", "No messages yet. Write one below.", dim());
    }
    for turn in thread.turns() {
        let turn_items = items.get(&turn.id()).map_or(&[][..], Vec::as_slice);
        let decisions = requests.get(&turn.id()).map_or(&[][..], Vec::as_slice);
        turn_body(
            &mut out,
            mirror,
            turn_items,
            decisions,
            bot,
            turn.carries().is_some(),
        );
        live_items(&mut out, mirror, thread, turn.id(), bot);
        for request in decisions.iter().filter(|r| r.is_open()) {
            let key = (thread.id(), request.id());
            let pending = model.submissions.get(&key).copied();
            let keys = answered_by_keys == Some(request.id());
            out.request(request, keys, pending, gutter, model.size.1 <= 20);
        }
        match turn.phase() {
            TurnPhase::Queued => {
                out.blank();
                out.text("", "queued", dim());
            }
            TurnPhase::Starting | TurnPhase::Running | TurnPhase::Finishing => {
                out.blank();
                out.text("", "working…", theme::working());
            }
            TurnPhase::Failed => {
                let why = match turn.outcome() {
                    Some(TurnOutcome::Failed { message }) => message.as_str(),
                    _ => "",
                };
                out.blank();
                out.text_styled(
                    "✗ ",
                    theme::error(),
                    &format!("the turn failed: {why}"),
                    theme::error().add_modifier(Modifier::BOLD),
                );
            }
            TurnPhase::Interrupted => {
                out.blank();
                out.text("", "interrupted", dim());
            }
            TurnPhase::WaitingOnUser | TurnPhase::Completed | TurnPhase::Cancelled => {}
        }
    }
    out.align(gutter, rule);
    out
}

// Items and decisions arrive in separate lists. Keep the decision record
// above the final answer, with live text and unanswered prompts below it.
fn turn_body(
    out: &mut Out,
    mirror: &ThreadMirror,
    items: &[&Item],
    decisions: &[&Request],
    bot: &str,
    inbox: bool,
) {
    let end = items
        .iter()
        .rposition(|i| {
            !matches!(
                i.content(),
                ItemContent::Harness(HarnessContent::AssistantMessage { .. })
            )
        })
        .map_or(0, |i| i + 1);
    let (turn_items, replies) = items.split_at(end);
    let mut at = 0;
    while at < turn_items.len() {
        let run = turn_items[at..]
            .iter()
            .take_while(|i| crate::tasks::reach(i).is_some())
            .count();
        if run > 0 {
            thread_tree(out, &turn_items[at..at + run]);
            at += run;
        } else {
            item_lines(out, mirror, turn_items[at], bot, inbox);
            at += 1;
        }
    }
    for request in decisions.iter().filter(|r| !r.is_open()) {
        request_lines(out, request, false, None, false);
    }
    for item in replies {
        item_lines(out, mirror, item, bot, inbox);
    }
}

fn live_items(
    out: &mut Out,
    mirror: &ThreadMirror,
    thread: &Thread,
    turn: botd_client::domain::TurnId,
    bot: &str,
) {
    for streaming in mirror
        .streaming
        .iter()
        .filter(|s| s.turn == turn && thread.item(s.item).is_none())
    {
        out.blank();
        match streaming.channel {
            DeltaChannel::AssistantText => {
                out.message(bot, String::new(), &streaming.text, Style::new());
            }
            DeltaChannel::Reasoning => {
                out.clipped("  ", &streaming.text, REASONING_LINES, true);
            }
            DeltaChannel::CommandOutput => {
                out.output(&streaming.text, true);
            }
        }
    }
}
fn item_lines(out: &mut Out, mirror: &ThreadMirror, item: &Item, bot: &str, inbox: bool) {
    let streamed = |channel| {
        mirror
            .streaming
            .iter()
            .find(|s| s.item == item.id() && s.channel == channel)
            .map(|s| s.text.as_str())
    };
    let status = item.status();
    match item.content() {
        ItemContent::UserMessage(message) => {
            out.message(
                if inbox { "inbox" } else { "user" },
                clock(item.id()),
                &message.text,
                theme::user(),
            );
        }
        ItemContent::Harness(content) => match content {
            HarnessContent::AssistantMessage { text } => {
                out.message(bot, String::new(), text, Style::new());
            }
            HarnessContent::Reasoning { text } => {
                out.blank();
                out.clipped("  ", text, REASONING_LINES, false);
            }
            HarnessContent::Plan { text } => {
                out.blank();
                out.text_styled("plan ", theme::tool(), text, Style::new());
            }
            HarnessContent::Command { command } => {
                out.blank();
                out.marked(status, "$ ", command, bold());
                match item.result() {
                    Some(ItemResult::Command { output, exit_code }) => {
                        if mirror.elided.contains(&item.id()) {
                            out.omitted(item.id());
                        } else {
                            out.output(output, true);
                        }
                        if let Some(code) = exit_code.filter(|c| *c != 0) {
                            out.text("    ", &format!("exit {code}"), dim());
                        }
                    }
                    _ => {
                        if let Some(text) = streamed(DeltaChannel::CommandOutput) {
                            out.output(text, true);
                        }
                    }
                }
            }
            HarnessContent::Tool { name, input } => {
                out.blank();
                let summary = input_summary(input);
                let width = u16::try_from(out.width).unwrap_or(u16::MAX);
                let label = crate::view::clip(name, width / 2);
                let room = width.saturating_sub(crate::view::text_width(&label) + 3);
                if out.expanded && label != *name {
                    out.marked(status, "", name, theme::tool());
                    out.text("  ", &summary, Style::new());
                } else {
                    let target = if out.expanded {
                        summary
                    } else {
                        crate::view::clip(&summary, room)
                    };
                    out.marked(status, &format!("{label} "), &target, Style::new());
                }
                if let Some(ItemResult::Tool { output, is_error }) = item.result() {
                    if *is_error {
                        out.text("  ", "error", theme::error());
                    }
                    if mirror.elided.contains(&item.id()) {
                        out.omitted(item.id());
                    } else if !output.is_null() {
                        out.output(&output_text(output), false);
                    }
                }
            }
            HarnessContent::FileChange { files } => {
                out.blank();
                for file in files {
                    let verb = match file.change {
                        FileChangeKind::Add => "added ",
                        FileChangeKind::Modify => "edited ",
                        FileChangeKind::Delete => "deleted ",
                    };
                    out.marked(status, verb, &file.path, Style::new());
                }
            }
        },
    }
}

/// The threads and tasks the agent reached in a row, as a tree under one
/// heading: subagents and workers it started, subtasks it filed and
/// threads it messaged, each with its state, and a subagent with the first
/// line of what it reported.
fn thread_tree(out: &mut Out, items: &[&Item]) {
    use crate::tasks::Reach;
    let reached: Vec<(&Item, Reach, String)> = items
        .iter()
        .filter_map(|i| crate::tasks::reach(i).map(|(r, t)| (*i, r, t)))
        .collect();
    let Some(last) = reached.len().checked_sub(1) else {
        return;
    };
    out.blank();
    let starts = reached
        .iter()
        .all(|(_, r, _)| matches!(r, Reach::Agent | Reach::Started));
    let heading = match (starts, reached.len()) {
        (true, 1) => "started a thread".to_owned(),
        (true, n) => format!("started {n} threads"),
        (false, 1) => "reached a thread".to_owned(),
        (false, n) => format!("reached {n} threads and tasks"),
    };
    out.text_styled("⑂ ", theme::tool(), &heading, theme::tool());
    for (n, (item, reach, title)) in reached.iter().enumerate() {
        let (branch, under) = if n == last {
            (if out.ascii { "+ " } else { "└ " }, "  ")
        } else if out.ascii {
            ("+ ", "| ")
        } else {
            ("├ ", "│ ")
        };
        let (mark, mark_style) = mark(item.status());
        let kind = crate::tasks::agent_input(item)
            .and_then(|i| i.get("subagent_type"))
            .and_then(|v| v.as_str())
            .map_or_else(String::new, |k| format!("  {k}"));
        out.lines.push(Line::from(vec![
            Span::styled(format!("  {branch}"), dim()),
            Span::styled(format!("{mark} "), mark_style),
            Span::styled(reach.verb(), dim()),
            Span::raw(title.clone()),
            Span::styled(kind, dim()),
        ]));
        let shown = match item.result() {
            Some(ItemResult::Tool { output, is_error }) if *is_error || *reach == Reach::Agent => {
                Some((output, *is_error))
            }
            _ => None,
        };
        if let Some((output, is_error)) = shown {
            let text = first_line(&output_text(output));
            let first = format!("  {under}  ⎿ {}", if is_error { "error: " } else { "" });
            let room = out.width.saturating_sub(first.chars().count()).max(1);
            let text = wrap(&text, room).into_iter().next().unwrap_or_default();
            out.lines.push(Line::from(vec![
                Span::styled(first, dim()),
                Span::styled(text, dim()),
            ]));
        }
    }
}

/// The mark before a tool-like item, running, done or failed, in its color.
fn mark(status: ItemStatus) -> (&'static str, Style) {
    match status {
        ItemStatus::InProgress => ("…", theme::working()),
        ItemStatus::Completed => ("●", theme::ok()),
        ItemStatus::Failed => ("✗", theme::error()),
        ItemStatus::Interrupted => ("○", dim()),
    }
}

// Keep the decision next to its subject on short terminals. Fall back to
// wrapped rows if the options would clip or run together.
fn inline_answers(out: &mut Out, labels: &[&str]) -> bool {
    if labels.is_empty()
        || labels.len() > 9
        || labels.iter().any(|s| s.chars().any(char::is_control))
    {
        return false;
    }
    let mut row = Line::default();
    for (index, label) in labels.iter().enumerate() {
        row.push_span(Span::styled(
            format!("  {} ", index + 1),
            theme::accent().add_modifier(Modifier::BOLD),
        ));
        row.push_span(Span::raw((*label).to_owned()));
    }
    if row.width() > out.width {
        return false;
    }
    out.lines.push(row);
    true
}

/// A request, with its numbered answers when `keys` says the number keys
/// go to it. Any other open request waits its turn.
fn request_lines(
    out: &mut Out,
    request: &Request,
    keys: bool,
    submission: Option<Submission>,
    compact: bool,
) {
    out.blank();
    let details = request.details();
    match request.resolution() {
        None => {
            match details {
                RequestDetails::Approval {
                    action, summary, ..
                } => {
                    let prompt = match action {
                        ApprovalAction::Command => "Allow this command?",
                        ApprovalAction::FileRead => "Allow this file read?",
                        ApprovalAction::FileChange => "Allow this file change?",
                        ApprovalAction::Tool => "Allow this tool call?",
                        ApprovalAction::Other => "Allow this action?",
                    };
                    out.text_styled(
                        "? ",
                        theme::attention().add_modifier(Modifier::REVERSED),
                        prompt,
                        bold(),
                    );
                    out.text("  ", summary, Style::new());
                }
                RequestDetails::Question { questions } => {
                    for question in questions {
                        out.text_styled(
                            "? ",
                            bold().add_modifier(Modifier::REVERSED),
                            &question.prompt,
                            bold(),
                        );
                    }
                }
            }
            if let Some(state) = submission {
                let label = match state {
                    Submission::Sending => "Submitting answer…",
                    Submission::Unknown => "Outcome unknown. Waiting for confirmation.",
                };
                out.text("  ", label, dim());
                return;
            }
            if !keys {
                out.text("  ", "Waiting for the request above.", dim());
                return;
            }
            let answers = choices(details);
            if compact && inline_answers(out, &answers) {
                return;
            }
            for (n, label) in answers.iter().enumerate() {
                out.text_styled(
                    &format!("  {} ", n + 1),
                    theme::accent().add_modifier(Modifier::BOLD),
                    label,
                    Style::new(),
                );
            }
            if compact {
                return;
            }
            let hint = match details {
                RequestDetails::Question { questions }
                    if questions.len() == 1
                        && (questions[0].free_text || questions[0].options.is_empty()) =>
                {
                    "Pick a number, or write an answer below."
                }
                RequestDetails::Question { questions } if questions.len() > 1 => {
                    "Answer with `bot decide`."
                }
                _ => "Press a number or tap an answer below.",
            };
            out.text("  ", hint, dim());
        }
        Some(resolution) => {
            let text = match resolution {
                RequestResolution::Answered { answer } => {
                    format!("answered: {}", answered_label(details, answer))
                }
                RequestResolution::Withdrawn => "the request was withdrawn".to_owned(),
                RequestResolution::Expired => "the request expired".to_owned(),
            };
            let what = match details {
                RequestDetails::Approval { summary, .. } => summary.clone(),
                RequestDetails::Question { questions } => questions
                    .first()
                    .map(|q| q.prompt.clone())
                    .unwrap_or_default(),
            };
            out.text("? ", &what, dim());
            out.text("  ", &text, dim());
        }
    }
}

fn answered_label(details: &RequestDetails, answer: &RequestAnswer) -> String {
    match (details, answer) {
        (RequestDetails::Approval { options, .. }, RequestAnswer::Choose { option }) => options
            .iter()
            .find(|o| &o.id == option)
            .map_or_else(|| option.clone(), |o| o.label.clone()),
        (RequestDetails::Question { questions }, RequestAnswer::Answers { answers }) => questions
            .iter()
            .filter_map(|q| {
                let a = answers.get(&q.id)?;
                let mut parts: Vec<String> = a
                    .selected
                    .iter()
                    .map(|s| {
                        q.options
                            .iter()
                            .find(|o| &o.id == s)
                            .map_or_else(|| s.clone(), |o| o.label.clone())
                    })
                    .collect();
                parts.extend(a.text.clone());
                Some(parts.join(", "))
            })
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    }
}

/// One line that says what a tool call is about.
pub fn input_summary(input: &serde_json::Value) -> String {
    const KEYS: &[&str] = &[
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
    ];
    if let Some(object) = input.as_object() {
        for key in KEYS {
            if let Some(text) = object.get(*key).and_then(|v| v.as_str()) {
                return first_line(text);
            }
        }
    }
    input.as_str().map(first_line).unwrap_or_default()
}

pub fn output_text(output: &serde_json::Value) -> String {
    match output {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

fn first_line(text: &str) -> String {
    const MAX: usize = 200;
    let line = text.lines().next().unwrap_or("");
    match line.char_indices().nth(MAX) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn wrap_breaks_at_spaces_and_splits_long_words() {
        assert_eq!(wrap("hello there world", 11), ["hello there", "world"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\nb", 10), ["a", "b"]);
        assert_eq!(wrap("", 10), [""]);
    }
}
