//! The update function: the model and one event in, the next model and
//! the effects to perform out. It does no I/O.

use std::collections::hash_map::Entry;

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use botd_client::domain::{
    DecisionAnswer, DecisionId, DecisionKind, RequestDetails, RequestId, ThreadId,
};
use botd_client::protocol::AgentDecision;

use crate::action::{self, Action, Context, Match, Motion};
use crate::edit;
use crate::model::{
    Command, Data, Draft, DraftKey, Effect, Event, Focus, Host, List, Mode, Model, Overlay, Screen,
    Submission,
};
use crate::side::{Hit, MenuPick, Queued};
use crate::tasks::{Card, CardId, Target};
use crate::tools::ToolKind;
use crate::transcript;
use crate::view::{self, Pick};
use crate::vim;

/// Lines a wheel notch scrolls.
const WHEEL: u16 = 3;

/// The layers keys are looked up in, in order. The pane prefix stands
/// alone; otherwise the focused pane's layers come first and the layers
/// that work everywhere last.
pub fn contexts(model: &Model, data: &Data) -> Vec<Context> {
    if model.panes {
        return vec![Context::Panes];
    }
    let mut contexts = match &model.overlay {
        Some(Overlay::Picker(_)) => vec![Context::Picker],
        Some(Overlay::Approval { .. }) => vec![Context::Approval, Context::Review],
        Some(Overlay::Review { .. }) => vec![Context::Review],
        Some(Overlay::Help { .. }) => vec![Context::Help],
        Some(Overlay::Task { .. }) => vec![Context::Task],
        Some(Overlay::Output { .. }) => vec![Context::Output],
        Some(Overlay::Details { .. }) => vec![Context::Details],
        None => match model.focus {
            Focus::Transcript => {
                let mut contexts = Vec::new();
                if open_request(model, data).is_some() {
                    contexts.push(Context::Request);
                }
                contexts.extend([Context::Transcript, Context::Global]);
                contexts
            }
            Focus::Composer(Mode::Insert) => vec![Context::ComposerInsert],
            Focus::Composer(Mode::Normal) if model.vim.operator.is_some() => {
                vec![Context::Operator, Context::Motion]
            }
            Focus::Composer(Mode::Normal) => vec![Context::ComposerNormal, Context::Motion],
            Focus::Composer(Mode::Visual { .. }) => {
                vec![Context::ComposerVisual, Context::Motion]
            }
            Focus::Side => vec![Context::Side, Context::Global],
        },
    };
    contexts.push(Context::Always);
    contexts
}

fn open_request<'a>(model: &Model, data: &Data<'a>) -> Option<&'a botd_client::domain::Request> {
    let thread = data.mirror(model)?.stream.thread()?;
    transcript::open_request(thread)
}

/// The open request, if it is the one the last frame drew with numbers.
/// A key read before the frame that shows a new request answers nothing.
fn answerable_request<'a>(
    model: &Model,
    data: &Data<'a>,
) -> Option<&'a botd_client::domain::Request> {
    open_request(model, data).filter(|r| Some(r.id()) == model.seen_request)
}

pub fn update(model: &mut Model, event: Event, data: &Data) -> Vec<Effect> {
    let effects = step(model, event, data);
    model.center_targets = crate::center::targets(model, data);
    effects
}

// The runtime saves the hit map from the actual terminal frame.
pub(crate) fn step(model: &mut Model, event: Event, data: &Data) -> Vec<Effect> {
    crate::center::reconcile(model, data);
    let contacts = prepare_input(model, data, &event);
    let effects = match event {
        Event::Output(key, result) => {
            crate::output::received(model, key, result);
            Vec::new()
        }
        Event::Resize(width, height) => {
            crate::approval::resize(model, (width, height));
            model.size = (width, height);
            Vec::new()
        }
        Event::Started { root, thread } => {
            started(model, &root, thread);
            Vec::new()
        }
        Event::DecisionFailed {
            thread,
            decision,
            unknown,
            reason,
        } => {
            failed(model.decisions.entry((thread, decision)), unknown);
            model.notice = Some(reason);
            vec![]
        }
        Event::AnswerFailed {
            thread,
            request,
            unknown,
            reason,
        } => {
            failed(model.submissions.entry((thread, request)), unknown);
            model.notice = Some(reason);
            vec![]
        }
        Event::ContactLost {
            decision,
            request,
            thread,
            reason,
            text,
        } => {
            if let Some(decision) = decision {
                model.decisions.remove(&(thread, decision));
            }
            contact_lost(model, data, thread, request, text);
            model.notice = Some(reason);
            vec![]
        }
        Event::Failed(message) => {
            model.notice = Some(message);
            vec![]
        }
        Event::StartFailed { root, reason } => {
            restore_start(model, &root);
            model.notice = Some(reason);
            vec![]
        }
        Event::MessageUnconfirmed { starting } => {
            unconfirmed(model, starting);
            vec![]
        }
        Event::Unsent {
            thread,
            text,
            reason,
        } => {
            restore(model, thread, text);
            model.notice = Some(reason);
            Vec::new()
        }
        Event::Paste(text) => {
            crate::commands::literal(model, data);
            paste(model, &text);
            Vec::new()
        }
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            model.notice = None;
            key_event(model, key, data)
        }
        Event::Notified(notification) => {
            if data.receives_notices() {
                model.notification = Some(crate::notify::line(&notification));
            }
            Vec::new()
        }
        Event::Tick => {
            model.spin = model.spin.wrapping_add(1);
            Vec::new()
        }
        // A mirror change needs only `settle`, below.
        Event::Changed | Event::Key(_) | Event::Focus(_) => Vec::new(),
        Event::Mouse(_) if model.slash.take().is_some() => vec![],
        Event::Mouse(mouse) => pointer(model, mouse, data),
    };
    settle_directory(model, contacts);
    settle(model, data);
    effects
}

fn prepare_input(model: &mut Model, data: &Data, event: &Event) -> bool {
    if !data.receives_notices() || matches!(event, Event::Key(_) | Event::Mouse(_)) {
        model.notification = None;
    }
    let contacts = model.in_contacts();
    if contacts
        && (matches!(event,Event::Key(k) if k.kind!=KeyEventKind::Release)
            || matches!(event, Event::Paste(_)))
    {
        model.directory.intent = None;
        model.directory.problem = None;
    }
    contacts
}

fn started(model: &mut Model, root: &str, thread: ThreadId) {
    model.pending_starts.remove(root);
    if matches!(&model.screen, Screen::Draft { root: r } if r == root) {
        model.drafts.remove(&DraftKey::New(root.into()));
        model.screen = Screen::Thread(thread);
        model.focus = Focus::Composer(Mode::Insert);
        model.scroll = 0;
    }
}

fn restore_start(model: &mut Model, root: &str) {
    if let Some(draft) = model.pending_starts.remove(root) {
        model.drafts.insert(DraftKey::New(root.into()), draft);
        if matches!(&model.screen, Screen::Draft {root: here} if here == root) {
            insert_mode(model);
        }
    }
}

fn unconfirmed(model: &mut Model, first: Option<String>) {
    if let Some(root) = first {
        model.pending_starts.remove(&root);
    }
    model.notice = Some("Send unconfirmed · check history before retrying".into());
}

fn failed<K>(entry: Entry<'_, K, Submission>, unknown: bool) {
    if let Entry::Occupied(mut pending) = entry {
        if unknown {
            pending.insert(Submission::Unknown);
        } else {
            pending.remove();
        }
    }
}

fn contact_lost(
    model: &mut Model,
    data: &Data,
    thread: ThreadId,
    request: Option<RequestId>,
    text: Option<String>,
) {
    if let Some(request) = request {
        model.submissions.remove(&(thread, request));
    }
    if model
        .directory
        .opened
        .as_ref()
        .is_some_and(|o| o.thread == thread)
    {
        model.directory = crate::contacts::Directory::default();
        model.screen = Screen::Empty;
        model.overlay = None;
        show_picker(model, Action::Contacts, data);
    }
    if let Some(text) = text {
        restore(model, thread, text);
    }
}

fn settle_directory(model: &mut Model, contacts: bool) {
    if contacts != model.in_contacts() {
        model.directory.intent = None;
        model.directory.problem = None;
        model.directory.refresh = model.in_contacts();
    }
    if model
        .directory
        .opened
        .as_ref()
        .is_some_and(|o| Some(o.thread) != model.thread())
    {
        model.directory.opened = None;
    }
}

fn restore(model: &mut Model, thread: ThreadId, text: String) {
    let draft = model.drafts.entry(DraftKey::Thread(thread)).or_default();
    let restored = if draft.text.is_empty() {
        text
    } else {
        format!("{text}\n")
    };
    draft.text.insert_str(0, &restored);
    draft.cursor += restored.len();
    if model.draft_key() == Some(DraftKey::Thread(thread))
        && let Focus::Composer(Mode::Visual { anchor, .. }) = &mut model.focus
    {
        *anchor += restored.len();
    }
}

/// Keeps focus, selections and scroll within what is on screen, and
/// notes the request the next frame draws.
fn settle(model: &mut Model, data: &Data) {
    if let Some(Overlay::Output { request, .. }) = model.overlay
        && crate::output::selected(model, data, request).is_none()
    {
        model.overlay = None;
    }
    if matches!(model.overlay, Some(Overlay::Review { .. }))
        && crate::review::current(model, data).is_none()
    {
        model.overlay = None;
    }
    crate::approval::settle(model, data);
    see_request(model, data);
    crate::commands::refresh(model, data);
    if matches!(model.focus, Focus::Composer(_)) && model.draft_key().is_none() {
        model.focus = Focus::Transcript;
    }
    if !matches!(model.focus, Focus::Composer(Mode::Normal)) {
        model.vim.operator = None;
    }
    let text = model.draft().map(|d| d.text.clone()).unwrap_or_default();
    if let Focus::Composer(Mode::Visual { anchor, .. }) = &mut model.focus {
        let mut at = (*anchor).min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        *anchor = at;
    }
    if model.focus == Focus::Side && !view::side_visible(model) {
        model.focus = Focus::Transcript;
    }
    settle_picker(model, data);
    if data.live_shell().is_none()
        && matches!(
            model.overlay,
            Some(Overlay::Task { .. } | Overlay::Details { .. })
        )
    {
        model.overlay = None;
    }
    // A decision that arrives or goes moves the tasks below it; the
    // selection stays on the task it was on.
    let decisions = crate::side::queue(data.live_shell()).len();
    if let Some(seen) = model.seen_decisions
        && model.side_selected >= seen
    {
        model.side_selected = model.side_selected + decisions - seen;
    }
    model.seen_decisions = Some(decisions);
    // An answer waits only while its question is open.
    if let Some(decision) = model.answering
        && open_question(data, decision).is_none()
    {
        model.answering = None;
    }
    let choices = crate::side::choices(model, data);
    model.side_selected = model.side_selected.min(choices.saturating_sub(1));
    // A task menu closes with its task, and keeps its selection on a row.
    if let Some(Overlay::Task { card, .. }) = model.overlay {
        match crate::tasks::card(model, data, card) {
            Some(card) => {
                let rows = crate::side::menu(model, &card, 0).len();
                if let Some(Overlay::Task { selected, .. }) = &mut model.overlay {
                    *selected = (*selected).min(rows.saturating_sub(1));
                }
            }
            None => model.overlay = None,
        }
    }
}

/// A request that just opened takes the keys from an empty composer, so
/// the number keys answer it.
fn see_request(model: &mut Model, data: &Data) {
    if !model.submissions.is_empty()
        && let Some(mirror) = data.mirror(model)
        && let Some(thread) = mirror.stream.thread()
    {
        model.submissions.retain(|(id, request), _| {
            *id != thread.id()
                || thread
                    .request(*request)
                    .is_none_or(botd_client::domain::Request::is_open)
        });
    }
    let open = open_request(model, data).map(botd_client::domain::Request::id);
    if open.is_some() && open != model.seen_request {
        let empty = model.draft().is_none_or(|d| d.text.is_empty());
        if matches!(model.focus, Focus::Composer(_)) && empty {
            model.focus = Focus::Transcript;
        }
        model.scroll = 0;
    }
    model.seen_request = open;
}

fn key_event(model: &mut Model, key: KeyEvent, data: &Data) -> Vec<Effect> {
    if let Some(effects) = crate::commands::key(model, data, key) {
        return effects;
    }
    if !model.panes
        && key.code == KeyCode::Char('g')
        && key.modifiers == KeyModifiers::CONTROL
        && let Some(Overlay::Picker(p)) = &mut model.overlay
        && p.list == List::Sessions
    {
        p.by_state = !p.by_state;
        p.selected = 0;
        return vec![];
    }
    if !model.panes
        && key.code == KeyCode::Tab
        && key.modifiers.is_empty()
        && let Some(Overlay::Picker(p)) = &mut model.overlay
        && p.list == List::Sessions
    {
        crate::center::select(p, None);
        return vec![];
    }
    let pending = model.vim.pending.take();
    if pending.is_none() && counting(model, key) {
        return Vec::new();
    }
    for context in contexts(model, data) {
        // ^x and ^c work even after a half-typed command.
        let pending = if context == Context::Always {
            None
        } else {
            pending
        };
        match action::lookup(context, key, pending) {
            Match::Action(action) => {
                if key.kind == KeyEventKind::Repeat && context == Context::Approval {
                    return vec![];
                }
                if key.kind == KeyEventKind::Repeat
                    && matches!(action, Action::Answer(_))
                    && let Some(request) = open_request(model, data)
                    && matches!(request.details(), RequestDetails::Approval { .. })
                {
                    return vec![];
                }
                if context == Context::Panes {
                    model.panes = false;
                    if !crate::leader::allowed(model, data, action) {
                        return vec![];
                    }
                }
                return run(model, context, action, data);
            }
            Match::Pending(c) => {
                model.vim.pending = Some(c);
                return Vec::new();
            }
            Match::None => {}
        }
    }
    if model.panes {
        // A key the prefix does not bind only leaves it.
        model.panes = false;
        return Vec::new();
    }
    if model.vim.operator.take().is_some() || pending.is_some() {
        model.vim.count = None;
        return Vec::new();
    }
    text_input(model, key);
    Vec::new()
}

/// A digit that adds to a count in the composer's normal and visual
/// modes. `0` starts no count: it is a motion.
fn counting(model: &mut Model, key: KeyEvent) -> bool {
    let composer = matches!(model.focus, Focus::Composer(m) if m != Mode::Insert);
    let plain = key.modifiers - KeyModifiers::SHIFT == KeyModifiers::NONE;
    match key.code {
        KeyCode::Char(d @ '0'..='9')
            if composer
                && plain
                && !model.panes
                && model.overlay.is_none()
                && (d != '0' || model.vim.count.is_some()) =>
        {
            let digit = d.to_digit(10).unwrap_or(0);
            let count = model.vim.count.unwrap_or(0);
            model.vim.count = Some(count.saturating_mul(10).saturating_add(digit).min(9999));
            true
        }
        _ => false,
    }
}

/// A key no action binds: typing, or a count.
fn text_input(model: &mut Model, key: KeyEvent) {
    let plain = key.modifiers - KeyModifiers::SHIFT == KeyModifiers::NONE;
    match (&mut model.overlay, model.focus) {
        (Some(Overlay::Picker(picker)), _) => match key.code {
            KeyCode::Char(c) if plain => {
                if picker.list == List::Model
                    && (c.is_control() || crate::contacts::clean(&c.to_string()).is_empty())
                {
                    return;
                }
                picker.query.push(c);
                picker.selected = 0;
            }
            KeyCode::Backspace => {
                picker.query.pop();
                picker.selected = 0;
            }
            _ => {}
        },
        (Some(_), _) => {}
        (None, Focus::Composer(Mode::Insert)) => {
            let Some(draft) = draft_mut(model) else {
                return;
            };
            let line = |motion| edit::motion(&draft.text, draft.cursor, motion, 1);
            let to = match key.code {
                KeyCode::Char(c) if plain => {
                    draft.insert(&c.to_string());
                    None
                }
                KeyCode::Backspace => {
                    draft.backspace();
                    None
                }
                KeyCode::Delete => {
                    draft.delete();
                    None
                }
                KeyCode::Left if draft.cursor > 0 => Some(edit::prev(&draft.text, draft.cursor)),
                KeyCode::Right => Some(edit::next(&draft.text, draft.cursor)),
                KeyCode::Up => line(Motion::Up).map(|(to, _)| to),
                KeyCode::Down => line(Motion::Down).map(|(to, _)| to),
                KeyCode::Home => Some(edit::line_start(&draft.text, draft.cursor)),
                KeyCode::End => Some(edit::line_end(&draft.text, draft.cursor)),
                _ => None,
            };
            if let Some(to) = to {
                draft.cursor = to;
            }
        }
        (None, _) => match key.code {
            KeyCode::Char(d @ '0'..='9') if plain && (d != '0' || model.vim.count.is_some()) => {
                let digit = d.to_digit(10).unwrap_or(0);
                let count = model.vim.count.unwrap_or(0);
                model.vim.count = Some(count.saturating_mul(10).saturating_add(digit).min(9999));
                return;
            }
            _ => {}
        },
    }
    model.vim.count = None;
}

pub(crate) fn paste(model: &mut Model, text: &str) {
    match &mut model.overlay {
        Some(Overlay::Picker(picker)) => {
            if picker.list == List::Model && crate::contacts::clean(text.trim()) != text.trim() {
                model.notice = Some("Paste one profile/model".into());
                return;
            }
            if picker.list == List::Contacts {
                let input = text.trim();
                if input.len() > 256 || crate::contacts::clean(input) != input {
                    model.directory.problem = Some("invalid address");
                    return;
                }
            }
            picker.query.push_str(text.trim());
            picker.selected = 0;
        }
        Some(_) => {}
        None => {
            if model.draft_key().is_some() {
                insert_mode(model);
                if let Some(draft) = draft_mut(model) {
                    draft.insert(&text.replace("\r\n", "\n"));
                }
            }
        }
    }
}

fn draft_mut(model: &mut Model) -> Option<&mut Draft> {
    let key = model.draft_key()?;
    Some(model.drafts.entry(key).or_default())
}

/// Focuses the composer in insert mode. What is typed until insert mode
/// ends is one change to undo.
fn insert_mode(model: &mut Model) {
    if model.focus == Focus::Composer(Mode::Insert) || model.draft_key().is_none() {
        return;
    }
    if let Some(draft) = draft_mut(model) {
        draft.snapshot();
    }
    model.focus = Focus::Composer(Mode::Insert);
}

fn open_viewer(model: &mut Model, data: &Data, split: Option<crate::Split>) -> Vec<Effect> {
    let Some(id) = crate::center::selected_thread(model, data) else {
        return Vec::new();
    };
    if model.host == Host::Plain {
        model.overlay = None;
        if split.is_none() {
            crate::tabs::add(model, data, id);
        }
        open(model, Pick::Thread(id));
        return Vec::new();
    }
    model.overlay = None;
    let Some(shell) = data.shell() else {
        return Vec::new();
    };
    let argv = crate::rex::attach(model, shell, id);
    vec![match split {
        Some(direction) => Effect::Split { direction, argv },
        None => Effect::NewTab(argv),
    }]
}

/// Runs a tool for the thread on screen, or first opens the list of files
/// or links to run it on.
fn open_tool(model: &mut Model, data: &Data, kind: ToolKind) -> Vec<Effect> {
    if !crate::tools::needs_pick(model, kind) {
        return crate::tools::launch(model, data, kind, None)
            .map(Effect::Tool)
            .into_iter()
            .collect();
    }
    if crate::tools::available(model, data, kind) {
        model.overlay = Some(Overlay::Picker(crate::model::Picker {
            list: List::Files(kind),
            ..crate::model::Picker::default()
        }));
    }
    Vec::new()
}

fn toggle_side(model: &mut Model) {
    model.side_toggled = !model.side_toggled;
    if view::side_visible(model) && !view::is_wide(model) {
        model.focus = Focus::Side;
    }
}

fn toggle_output(model: &mut Model, data: &Data) {
    if !data.mirror(model).is_some_and(transcript::has_output) {
        return;
    }
    model.expanded_output = if model.output_expanded() {
        None
    } else {
        model.thread()
    };
    let layout = view::layout(model, data);
    model.scroll = model.scroll.min(view::max_scroll(model, data, &layout));
}

pub(crate) fn run(model: &mut Model, context: Context, action: Action, data: &Data) -> Vec<Effect> {
    let typed = model.vim.count.take();
    let count = typed.unwrap_or(1);
    let count16 = u16::try_from(count).unwrap_or(u16::MAX);
    let layout = view::layout(model, data);
    match action {
        Action::Panes => {
            model.vim = crate::model::Vim::default();
            model.panes = true;
        }
        Action::FocusLeft | Action::FocusDown | Action::FocusUp | Action::FocusRight => {
            focus_toward(model, action);
        }
        Action::OpenPicker | Action::Palette | Action::Contacts | Action::SessionModel => {
            show_picker(model, action, data);
        }
        Action::Approve | Action::Deny | Action::ConfirmDecision => {
            return crate::approval::act(model, data, action);
        }
        Action::Review => review_request(model, data),
        Action::Help => model.overlay = Some(Overlay::Help { scroll: 0 }),
        Action::Quit => model.quit = true,
        Action::Close => model.overlay = None,
        Action::Details | Action::Chat | Action::Fold | Action::Unfold => {
            task_action(model, action, data);
        }
        Action::Tool(kind) => return open_tool(model, data, kind),
        Action::PreviousTab | Action::NextTab | Action::CloseTab => {
            crate::tabs::navigate(model, data, action);
        }
        Action::NewTab => return open_viewer(model, data, None),
        Action::Split(direction) => return open_viewer(model, data, Some(direction)),
        Action::ToggleSide => toggle_side(model),
        Action::FocusNext => focus_next(model),
        Action::Interrupt | Action::Answer(_) => return request_action(model, action, data),
        Action::Down | Action::Up | Action::Top | Action::Bottom => {
            movement(model, context, action, count, data, &layout);
        }
        Action::HalfDown => {
            let half = (layout.transcript.height / 2).max(1);
            model.scroll = model.scroll.saturating_sub(half.saturating_mul(count16));
        }
        Action::HalfUp => {
            let half = (layout.transcript.height / 2).max(1);
            let max = view::max_scroll(model, data, &layout);
            model.scroll = model
                .scroll
                .saturating_add(half.saturating_mul(count16))
                .min(max);
        }
        Action::InspectOutput | Action::FetchOutput | Action::OlderOutput | Action::NewerOutput => {
            return crate::output::act(model, data, action)
                .into_iter()
                .collect();
        }
        Action::ToggleOutput => toggle_output(model, data),
        Action::Compose => insert_mode(model),
        Action::Send => return send(model, data),
        Action::Leave => {
            model.focus = Focus::Transcript;
            if context == Context::Side && !view::is_wide(model) {
                model.side_toggled = false;
            }
        }
        Action::Cancel if context == Context::Panes => {}
        Action::Newline
        | Action::DeleteWordBack
        | Action::DeleteLineBack
        | Action::NormalMode
        | Action::Cancel
        | Action::Insert
        | Action::Append
        | Action::InsertStart
        | Action::AppendEnd
        | Action::OpenBelow
        | Action::OpenAbove
        | Action::Move(_)
        | Action::Operator(_)
        | Action::Lines(_)
        | Action::Object { .. }
        | Action::DeleteChar
        | Action::DeleteCharBack
        | Action::DeleteToEnd
        | Action::ChangeToEnd
        | Action::Substitute
        | Action::SubstituteLine
        | Action::YankLine
        | Action::Replace(_)
        | Action::Join
        | Action::ToggleCase
        | Action::PasteAfter
        | Action::PasteBefore
        | Action::Undo
        | Action::Redo
        | Action::Visual
        | Action::VisualLine
        | Action::SwapEnds => vim::vim(model, action, typed),
        Action::WriteContact => write_contact(model, data),
        Action::Choose => return choose_and_run(model, context, data),
    }
    Vec::new()
}

fn write_contact(model: &mut Model, data: &Data) {
    if crate::contacts::can_write(model, data) {
        choose(model, Context::Picker, data);
        if let Some(selection) = &mut model.directory.intent {
            selection.write = true;
        }
    }
}

fn review_request(model: &mut Model, data: &Data) {
    if let Some(request) = answerable_request(model, data)
        && let Some(thread) = model.thread()
    {
        model.overlay = Some(Overlay::Review {
            thread,
            request: request.id(),
            scroll: 0,
        });
    }
}

/// Interrupting the running turn, or answering the open request.
fn request_action(model: &mut Model, action: Action, data: &Data) -> Vec<Effect> {
    let Some(thread) = model.thread() else {
        return Vec::new();
    };
    if !crate::contacts::operator(data.status) {
        model.notice = Some("read only · operator connection required".into());
        return vec![];
    }
    let command = match action {
        Action::Interrupt => data
            .mirror(model)
            .and_then(|m| m.stream.thread())
            .and_then(|t| t.in_flight_turn())
            .map(|t| Command::Interrupt(t.id())),
        Action::Answer(n) => answerable_request(model, data).and_then(|request| {
            let answer = transcript::choose(request.details(), n)?;
            if matches!(request.details(), RequestDetails::Approval { .. }) {
                let Entry::Vacant(slot) = model.submissions.entry((thread, request.id())) else {
                    return None;
                };
                slot.insert(Submission::Sending);
            }
            Some(Command::Answer {
                request: request.id(),
                answer,
            })
        }),
        _ => None,
    };
    command
        .map(|command| Effect::Send { thread, command })
        .into_iter()
        .collect()
}

fn movement(
    model: &mut Model,
    context: Context,
    action: Action,
    count: u32,
    data: &Data,
    layout: &view::Layout,
) {
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    let step = |at: usize, len: usize| match action {
        Action::Down => at.saturating_add(count).min(len.saturating_sub(1)),
        Action::Up => at.saturating_sub(count),
        Action::Top => 0,
        _ => len.saturating_sub(1),
    };
    let context = if context == Context::Panes {
        if model.focus == Focus::Side {
            Context::Side
        } else {
            Context::Transcript
        }
    } else {
        context
    };
    match context {
        Context::Transcript => {
            let max = view::max_scroll(model, data, layout);
            let count = u16::try_from(count).unwrap_or(u16::MAX);
            model.scroll = match action {
                Action::Down => model.scroll.saturating_sub(count),
                Action::Up => model.scroll.saturating_add(count).min(max),
                Action::Top => max,
                _ => 0,
            };
        }
        Context::Side => {
            let len = crate::side::choices(model, data);
            model.side_selected = step(model.side_selected, len);
        }
        Context::Task => {
            let len = menu_len(model, data);
            if let Some(Overlay::Task { selected, .. }) = &mut model.overlay {
                *selected = step(*selected, len);
            }
        }
        Context::Review => {
            if let Some(max) = crate::approval::limit(model, data, layout.overlay_rows)
                && let Some(Overlay::Approval { scroll, .. }) = &mut model.overlay
            {
                *scroll = step((*scroll).min(max), max + 1);
            } else if let Some(request) = crate::review::current(model, data) {
                let len = crate::review::lines(request, layout.overlay_rows.width).len();
                let max = len.saturating_sub(usize::from(layout.overlay_rows.height));
                if let Some(Overlay::Review { scroll, .. }) = &mut model.overlay {
                    *scroll = step((*scroll).min(max), max + 1);
                }
            }
        }
        Context::Output => {
            if let Some(Overlay::Output { body, scroll, .. }) = &mut model.overlay {
                let len = body
                    .lines(layout.overlay_rows.width)
                    .len()
                    .saturating_sub(usize::from(layout.overlay_rows.height));
                *scroll = u16::try_from(step(usize::from(*scroll), len + 1)).unwrap_or(u16::MAX);
            }
        }
        Context::Details => {
            if let Some(Overlay::Details { target, .. }) = model.overlay {
                let len = crate::tasks::details(model, data, target, layout.overlay_rows.width)
                    .1
                    .len();
                if let Some(Overlay::Details { scroll, .. }) = &mut model.overlay {
                    let at = step(usize::from(*scroll), len);
                    *scroll = u16::try_from(at).unwrap_or(u16::MAX);
                }
            }
        }
        Context::Picker => {
            let len = view::picker_rows(model, data).len();
            if let Some(Overlay::Picker(picker)) = &mut model.overlay {
                picker.selected = step(picker.selected, len);
            }
        }
        Context::Help => {
            let len = view::help_lines(layout.overlay_rows.width).len();
            if let Some(Overlay::Help { scroll }) = &mut model.overlay {
                let at = step(usize::from(*scroll), len);
                *scroll = u16::try_from(at).unwrap_or(u16::MAX);
            }
        }
        _ => {}
    }
}

/// The agent's question with this id, while it waits for an answer.
pub fn open_question<'a>(data: &Data<'a>, decision: DecisionId) -> Option<&'a AgentDecision> {
    data.shell()?
        .agent_decisions
        .iter()
        .find(|d| d.decision == decision && d.kind == DecisionKind::Question)
}

/// An answer typed for a question: one of its options, by number or by
/// its words, or else the person's own words.
fn decision_answer(options: &[String], text: &str) -> DecisionAnswer {
    let picked = text
        .parse::<usize>()
        .ok()
        .and_then(|n| options.get(n.checked_sub(1)?))
        .or_else(|| options.iter().find(|o| o.eq_ignore_ascii_case(text)));
    match picked {
        Some(option) => DecisionAnswer::Choose {
            option: option.clone(),
        },
        None => DecisionAnswer::Text {
            text: text.to_owned(),
        },
    }
}

fn send(model: &mut Model, data: &Data) -> Vec<Effect> {
    if !matches!(
        data.status,
        botd_client::Status::Connected {
            role: botd_client::protocol::Role::Operator,
            ..
        }
    ) {
        model.notice = Some("read only · operator connection required".into());
        return vec![];
    }
    if data.live_shell().is_none() || (model.thread().is_some() && data.mirror(model).is_none()) {
        model.notice = Some("waiting for a live conversation".into());
        return vec![];
    }
    let Some(draft) = model.draft() else {
        return Vec::new();
    };
    let selection = draft.selection.clone();
    let text = draft.text.trim().to_owned();
    if text.is_empty() {
        return Vec::new();
    }
    let effect = match &mut model.screen {
        Screen::Thread(thread) => {
            let thread = *thread;
            let answer = answerable_request(model, data)
                .and_then(|r| Some((r.id(), transcript::answer_text(r.details(), &text)?)));
            let question = model
                .answering
                .and_then(|d| open_question(data, d))
                .filter(|d| d.thread == thread);
            let command = match (answer, question) {
                (Some((request, answer)), _) => Command::Answer { request, answer },
                (None, Some(question)) => {
                    model.answering = None;
                    Command::Decide {
                        decision: question.decision,
                        answer: decision_answer(&question.options, &text),
                    }
                }
                (None, None) => Command::Message(text),
            };
            Effect::Send { thread, command }
        }
        Screen::Draft { root } => Effect::Start {
            root: root.clone(),
            selection,
            title: title_from(&text),
            prompt: text,
        },
        Screen::Empty => return Vec::new(),
    };
    match &effect {
        Effect::Start { root, .. } => {
            if let Some(draft) = model.drafts.remove(&DraftKey::New(root.clone())) {
                model.pending_starts.insert(root.clone(), draft);
            }
        }
        Effect::Send { thread, .. } => {
            model.drafts.remove(&DraftKey::Thread(*thread));
        }
        _ => {}
    }
    model.scroll = 0;
    vec![effect]
}

/// The first line of a prompt, cut to a title's length.
pub fn title_from(prompt: &str) -> String {
    const MAX: usize = 60;
    let line = prompt.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return "New session".to_owned();
    }
    match line.char_indices().nth(MAX) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line.to_owned(),
    }
}

/// Moves focus to the next pane: conversation, composer, task pane.
fn focus_next(model: &mut Model) {
    let side = view::side_visible(model);
    let composer = model.draft_key().is_some();
    model.focus = match model.focus {
        Focus::Transcript if composer => {
            insert_mode(model);
            model.focus
        }
        Focus::Transcript | Focus::Composer(_) if side => Focus::Side,
        _ => Focus::Transcript,
    };
    if !view::is_wide(model) && model.focus != Focus::Side {
        model.side_toggled = false;
    }
}

/// Moves focus one pane in the direction of a pane key. The task pane is
/// on the right; the conversation is above the composer.
fn focus_toward(model: &mut Model, action: Action) {
    let composer = model.draft_key().is_some();
    match (action, model.focus) {
        (Action::FocusLeft, Focus::Side) => {
            model.focus = Focus::Transcript;
            if !view::is_wide(model) {
                model.side_toggled = false;
            }
        }
        (Action::FocusRight, Focus::Transcript | Focus::Composer(_))
            if model.screen != Screen::Empty =>
        {
            if !view::side_visible(model) {
                model.side_toggled = !model.side_toggled;
            }
            model.focus = Focus::Side;
        }
        (Action::FocusUp, Focus::Composer(_)) => model.focus = Focus::Transcript,
        (Action::FocusDown, Focus::Transcript) if composer => insert_mode(model),
        _ => {}
    }
}

fn show_picker(model: &mut Model, action: Action, data: &Data) {
    if action == Action::Palette {
        model.command_scope = Some(crate::commands::Scope::current(model, data));
    }

    let list = match action {
        Action::Palette => List::Commands,
        Action::SessionModel => List::Model,
        Action::Contacts if !model.in_contacts() => List::Contacts,
        _ => List::Sessions,
    };
    model.overlay = Some(Overlay::Picker(crate::model::Picker {
        list,
        ..crate::model::Picker::default()
    }));
}

/// A shell update can arrive before Enter or a tap on the previous frame.
fn selected_pick(model: &Model, data: &Data, index: usize) -> Option<Pick> {
    match view::picker_rows(model, data).into_iter().nth(index)?.pick {
        Pick::Contact(_) => None,
        other => Some(other),
    }
}

/// Chooses the selected row; a command of the palette runs, with the
/// effects it asks for.
fn choose_and_run(model: &mut Model, context: Context, data: &Data) -> Vec<Effect> {
    if context == Context::Picker
        && let Some(Overlay::Picker(picker)) = &model.overlay
        && let Some(pick) = view::picker_rows(model, data)
            .into_iter()
            .nth(picker.selected)
            .map(|r| r.pick)
    {
        match pick {
            Pick::Model(choice) => {
                if crate::commands::allowed(model, data, Action::SessionModel)
                    && let Screen::Draft { root } = &model.screen
                {
                    if !choice.is_empty() && choice.parse::<botd_client::SessionModel>().is_err() {
                        model.notice = Some("Enter profile/model".into());
                        return vec![];
                    }
                    model
                        .drafts
                        .entry(DraftKey::New(root.clone()))
                        .or_default()
                        .selection = (!choice.is_empty()).then_some(choice);
                    model.overlay = None;
                    insert_mode(model);
                } else {
                    model.notice = Some("Waiting for a live operator connection".into());
                }
                return vec![];
            }
            Pick::Run(context, action) => {
                model.overlay = None;
                if model.command_scope != Some(crate::commands::Scope::current(model, data))
                    || !crate::commands::allowed(model, data, action)
                {
                    model.notice = Some("Command context changed".into());
                    return vec![];
                }
                return run(model, context, action, data);
            }
            Pick::File(kind, file) => {
                let launch = crate::tools::launch(model, data, kind, Some(&file));
                model.overlay = None;
                return launch.map(Effect::Tool).into_iter().collect();
            }
            Pick::Contact(_) | Pick::Thread(_) | Pick::New(_) => {}
        }
    }
    choose(model, context, data);
    Vec::new()
}

fn choose(model: &mut Model, context: Context, data: &Data) {
    match context {
        Context::Picker => {
            let Some(Overlay::Picker(picker)) = &model.overlay else {
                return;
            };
            if picker.list == List::Contacts {
                crate::contacts::choose(model, data, picker.selected, &picker.query.clone());
            } else if let Some(pick) = selected_pick(model, data, picker.selected) {
                model.overlay = None;
                open(model, pick);
            }
        }
        Context::Side => {
            let queue = crate::side::queue(data.live_shell());
            if let Some(&queued) = queue.get(model.side_selected) {
                open(model, Pick::Thread(queued.thread()));
                if let Queued::Agent(d) = queued
                    && matches!(d.kind, DecisionKind::Approval { .. })
                {
                    crate::approval::open(model, data, d);
                }
                if let Queued::Agent(d) = queued
                    && d.kind == DecisionKind::Question
                {
                    model.answering = Some(d.decision);
                    insert_mode(model);
                }
            } else if let Some(card) = crate::side::selected_card(model, data) {
                model.overlay = Some(Overlay::Task {
                    card: card.id,
                    selected: 0,
                });
            }
        }
        Context::Task => {
            let Some(Overlay::Task { card, selected }) = model.overlay else {
                return;
            };
            let Some(card) = crate::tasks::card(model, data, card) else {
                return;
            };
            let Some((_, pick)) = crate::side::menu(model, &card, 0).into_iter().nth(selected)
            else {
                return;
            };
            match pick {
                MenuPick::Details => {
                    model.overlay = Some(Overlay::Details {
                        target: card.id.target(),
                        scroll: 0,
                    });
                }
                MenuPick::Chat => {
                    if let Some(thread) = card.chat {
                        chat(model, thread);
                    }
                }
                MenuPick::Open(target) => open_target(model, target),
            }
        }
        _ => {}
    }
}

/// The task pane's own actions on the task selected or open.
fn task_action(model: &mut Model, action: Action, data: &Data) {
    if data.live_shell().is_none() {
        return;
    }
    match action {
        Action::Details => {
            if let Some(card) = acted_card(model, data) {
                model.overlay = Some(Overlay::Details {
                    target: card.id.target(),
                    scroll: 0,
                });
            }
        }
        Action::Chat => {
            let thread = match model.overlay {
                Some(Overlay::Details { target, .. }) => details_thread(model, data, target),
                _ => acted_card(model, data).and_then(|c| c.chat),
            };
            if let Some(thread) = thread {
                chat(model, thread);
            }
        }
        Action::Fold | Action::Unfold => {
            if let Some(card) = crate::side::selected_card(model, data) {
                if action == Action::Fold {
                    model.folded.insert(card.id);
                } else {
                    model.folded.remove(&card.id);
                }
            }
        }
        _ => {}
    }
}

fn menu_len(model: &Model, data: &Data) -> usize {
    let Some(Overlay::Task { card, .. }) = model.overlay else {
        return 0;
    };
    crate::tasks::card(model, data, card).map_or(0, |c| crate::side::menu(model, &c, 0).len())
}

/// The task the keys act on: the one whose menu is open, or the one
/// selected in the pane.
fn acted_card(model: &Model, data: &Data) -> Option<Card> {
    match model.overlay {
        Some(Overlay::Task { card, .. }) => crate::tasks::card(model, data, card),
        _ => crate::side::selected_card(model, data),
    }
}

/// Opens the conversation `thread` with the composer ready.
pub(crate) fn chat(model: &mut Model, thread: ThreadId) {
    model.overlay = None;
    open(model, Pick::Thread(thread));
    insert_mode(model);
}

/// Opens a thread of a task: botd's own in the main pane, a subagent in
/// its details.
fn open_target(model: &mut Model, target: Target) {
    match target {
        Target::Thread(thread) => {
            model.overlay = None;
            open(model, Pick::Thread(thread));
        }
        Target::Task(task) => {
            model.overlay = Some(Overlay::Task {
                card: CardId::Task(task),
                selected: 0,
            });
        }
        Target::Agent { .. } => {
            model.overlay = Some(Overlay::Details { target, scroll: 0 });
        }
    }
}

/// The thread a details overlay's chat is in.
fn details_thread(model: &Model, data: &Data, target: Target) -> Option<ThreadId> {
    match target {
        Target::Thread(thread) | Target::Agent { thread, .. } => Some(thread),
        Target::Task(task) => crate::tasks::card(model, data, CardId::Task(task))?.chat,
    }
}

pub(crate) fn open(model: &mut Model, pick: Pick) {
    model.expanded_output = None;
    model.scroll = 0;
    model.answering = None;
    model.vim = crate::model::Vim::default();
    if !view::is_wide(model) {
        model.side_toggled = false;
    }
    match pick {
        Pick::Thread(id) => {
            crate::tabs::replace(model, id);
            model.screen = Screen::Thread(id);
            model.focus = Focus::Transcript;
        }
        Pick::Contact(_) | Pick::Model(_) | Pick::Run(..) | Pick::File(..) => {}
        Pick::New(root) => {
            model.screen = Screen::Draft { root };
            model.focus = Focus::Transcript;
            insert_mode(model);
        }
    }
}

fn hit(rect: Rect, x: u16, y: u16) -> bool {
    rect.contains(Position::new(x, y))
}

fn tap_transcript(model: &mut Model, data: &Data, area: Rect, x: u16, y: u16) {
    model.focus = Focus::Transcript;
    if hit(area, x, y)
        && let Some(id) = view::omitted_at(model, data, area, y)
    {
        crate::output::open(model, data, id);
    }
}

fn pointer(model: &mut Model, mouse: MouseEvent, data: &Data) -> Vec<Effect> {
    let layout = view::layout(model, data);
    let (x, y) = (mouse.column, mouse.row);
    if model.panes {
        return leader_pointer(model, data, mouse, layout.transcript_box);
    }
    if let Some(effects) = center_pointer(model, data, mouse, layout.center) {
        return effects;
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            model.notice = None;
            if let Some((_, id)) = layout.tabs.iter().find(|(r, _)| hit(*r, x, y)) {
                crate::tabs::select(model, data, *id);
                return vec![];
            }
            if let Some((_, action)) = layout.bar_targets.iter().find(|(r, _)| hit(*r, x, y)) {
                let context = bar_context(model, data, action);
                return run(model, context, *action, data);
            }
            match (&model.overlay, layout.overlay) {
                (Some(Overlay::Picker(_)), None) => {
                    model.overlay = None;
                    return vec![];
                }
                (Some(Overlay::Picker(picker)), Some(area)) => {
                    if hit(layout.overlay_rows, x, y) {
                        let height = usize::from(layout.overlay_rows.height);
                        let first = (picker.selected + 1).saturating_sub(height);
                        let row = first + usize::from(y - layout.overlay_rows.y);
                        if row < view::picker_rows(model, data).len() {
                            if let Some(Overlay::Picker(picker)) = &mut model.overlay {
                                picker.selected = row;
                            }
                            return choose_and_run(model, Context::Picker, data);
                        }
                    } else if !hit(area, x, y) {
                        model.overlay = None;
                    }
                    return Vec::new();
                }
                (Some(Overlay::Task { selected, .. }), Some(area)) if hit(area, x, y) => {
                    if hit(layout.overlay_rows, x, y) {
                        let height = layout.overlay_rows.height;
                        let first = crate::side::first_row((*selected, *selected), height);
                        let row = first + usize::from(y - layout.overlay_rows.y);
                        if row < menu_len(model, data) {
                            if let Some(Overlay::Task { selected, .. }) = &mut model.overlay {
                                *selected = row;
                            }
                            choose(model, Context::Task, data);
                        }
                    }
                    return Vec::new();
                }
                (Some(_), Some(area)) => {
                    if !hit(area, x, y) {
                        model.overlay = None;
                    }
                    return Vec::new();
                }
                _ => {}
            }
            if let Some(side) = layout.side.filter(|r| hit(*r, x, y)) {
                tap_side(model, data, side, (x, y));
            } else if hit(layout.composer_box, x, y) {
                insert_mode(model);
            } else if hit(layout.transcript_box, x, y) {
                tap_transcript(model, data, layout.transcript, x, y);
            }
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let up = mouse.kind == MouseEventKind::ScrollUp;
            scroll(model, data, &layout, up);
        }
        _ => {}
    }
    Vec::new()
}

fn scroll(model: &mut Model, data: &Data, layout: &view::Layout, up: bool) {
    let action = if up { Action::Up } else { Action::Down };
    match &mut model.overlay {
        Some(Overlay::Picker(_)) => {
            movement(model, Context::Picker, action, 1, data, layout);
        }
        Some(Overlay::Task { .. }) => {
            movement(model, Context::Task, action, 1, data, layout);
        }
        Some(Overlay::Review { .. } | Overlay::Approval { .. }) => {
            movement(model, Context::Review, action, WHEEL.into(), data, layout);
        }
        Some(Overlay::Output { .. }) => {
            movement(model, Context::Output, action, WHEEL.into(), data, layout);
        }
        Some(Overlay::Help { scroll } | Overlay::Details { scroll, .. }) => {
            *scroll = if up {
                scroll.saturating_sub(WHEEL)
            } else {
                scroll.saturating_add(WHEEL)
            };
        }
        None => {
            let max = view::max_scroll(model, data, layout);
            model.scroll = if up {
                model.scroll.saturating_add(WHEEL).min(max)
            } else {
                model.scroll.saturating_sub(WHEEL)
            };
        }
    }
}

/// A tap in the task pane: a decision opens its session, a task its menu,
/// and a thread of the tree opens itself.
fn tap_side(model: &mut Model, data: &Data, side: Rect, (x, y): (u16, u16)) {
    // The rows as drawn: focus changes the pane's edges, so it moves last.
    let inner = crate::side::inner(model, data, side);
    let (rows, span) = crate::side::rows(model, data, inner.width);
    let first = crate::side::first_row(span, inner.height);
    if !hit(inner, x, y) {
        return;
    }
    let at = first + usize::from(y - inner.y);
    let decisions = crate::side::queue(data.live_shell()).len();
    let Some(target) = rows.get(at).and_then(|r| r.hit) else {
        return;
    };
    model.focus = Focus::Side;
    match target {
        Hit::Decision(n) => {
            model.side_selected = n;
            choose(model, Context::Side, data);
        }
        Hit::Card(n) => {
            model.side_selected = decisions + n;
            choose(model, Context::Side, data);
        }
        Hit::Open(target) => open_target(model, target),
    }
}

/// The same action, whatever option an answer carries.
fn same(a: Action, b: Action) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}

fn center_pointer(
    model: &mut Model,
    data: &Data,
    mouse: MouseEvent,
    center: Option<Rect>,
) -> Option<Vec<Effect>> {
    let (x, y) = (mouse.column, mouse.row);
    if let Some(area) = center
        && hit(area, x, y)
    {
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let target = crate::center::hit(model, data, area, y);
            if target.is_none() {
                return Some(vec![]);
            }
            if model.overlay.is_none() {
                show_picker(model, Action::OpenPicker, data);
            }
            if let Some(Overlay::Picker(p)) = &mut model.overlay {
                match target {
                    Some(crate::center::Hit::Filter(f)) => crate::center::select(p, Some(f)),
                    Some(crate::center::Hit::Entry(n, _)) => {
                        p.selected = n;
                        return Some(choose_and_run(model, Context::Picker, data));
                    }
                    None => {}
                }
            }
            return Some(vec![]);
        }
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
        ) && model.overlay.is_none()
        {
            show_picker(model, Action::OpenPicker, data);
        }
    }
    None
}

fn bar_context(model: &Model, data: &Data, action: &Action) -> Context {
    contexts(model, data)
        .into_iter()
        .find(|c| {
            action::ACTIONS
                .iter()
                .any(|s| s.context == *c && same(s.action, *action))
        })
        .unwrap_or(Context::Global)
}

fn leader_pointer(model: &mut Model, data: &Data, mouse: MouseEvent, area: Rect) -> Vec<Effect> {
    if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
        let action = crate::leader::hit(model, data, area, mouse.column, mouse.row);
        model.panes = false;
        if let Some(a) = action {
            return run(model, Context::Panes, a, data);
        }
    }
    vec![]
}

fn settle_picker(model: &mut Model, data: &Data) {
    model.seen_contacts.clear();
    if crate::center::focused(model).is_none() {
        model.seen_session = None;
    }
    if matches!(model.overlay, Some(Overlay::Picker(_))) {
        let rows = view::picker_rows(model, data);
        if let Some(Overlay::Picker(picker)) = &mut model.overlay {
            if picker.list == List::Sessions {
                if let Some(row) = rows.get(picker.selected) {
                    model.seen_session = Some((data.status.clone(), row.pick.clone()));
                }
            } else {
                picker.selected = picker.selected.min(rows.len().saturating_sub(1));
            }
            if picker.list == List::Contacts {
                model.seen_contacts = rows
                    .into_iter()
                    .map(|r| match r.pick {
                        Pick::Contact(target) => target,
                        _ => None,
                    })
                    .collect();
            }
        }
    }
}
