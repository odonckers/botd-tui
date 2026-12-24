//! One transient detail view for bodies omitted by the thread subscription.
use botd_client::domain::{Item, ItemId, ItemResult, LogId, ThreadId};
use botd_client::protocol::{ErrorCode, Role};
use botd_client::{CommandError, Status, SyncState};

use crate::{Action, Data, Effect, Model, Overlay, transcript};

/// A response belongs to one opening of an item, even after closing and reopening it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputRequest {
    pub thread: ThreadId,
    pub item: ItemId,
    log: LogId,
    attempt: u64,
}

/// Only display text is kept. Never forward a server diagnostic or arbitrary JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputBody {
    Ready,
    Loading,
    Failed(&'static str),
    Text(String),
}

const LIMIT: usize = 16 * 1024;

fn clean(c: char) -> char {
    match c {
        '\n' => c,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
        c if c.is_control() => ' ',
        c => c,
    }
}

pub(super) fn received(model: &mut Model, key: OutputRequest, result: OutputBody) {
    if let Some(Overlay::Output { request, body, .. }) = &mut model.overlay
        && *request == key
        && *body == crate::OutputBody::Loading
    {
        *body = result;
    }
}

impl OutputBody {
    /// Accept command text and tool text blocks only.
    pub fn received(reply: Result<Option<ItemResult>, CommandError>) -> Self {
        let result = match reply {
            Ok(Some(result)) => result,
            Ok(None) => return Self::Failed("Output unavailable"),
            Err(CommandError::Server {
                code: ErrorCode::Forbidden,
                ..
            }) => return Self::Failed("Access refused"),
            Err(CommandError::Server {
                code: ErrorCode::TooLarge,
                ..
            }) => return Self::Failed("Output exceeds server limit"),
            Err(_) => return Self::Failed("Could not load output"),
        };
        let mut text = String::new();
        let mut append = |part: &str| {
            if !text.is_empty() {
                text.push('\n');
            }
            text.extend(
                part.chars()
                    .map(clean)
                    .take((LIMIT + 1).saturating_sub(text.len())),
            );
            text.len() > LIMIT
        };
        match &result {
            ItemResult::Command { output, .. }
            | ItemResult::Tool {
                output: serde_json::Value::String(output),
                ..
            } => {
                append(output);
            }
            ItemResult::Tool {
                output: serde_json::Value::Array(blocks),
                ..
            } => {
                for block in blocks {
                    if (block.get("type").is_some_and(|t| t == "text")
                        || block.as_object().is_some_and(|map| map.len() == 1))
                        && let Some(part) = block.get("text").and_then(serde_json::Value::as_str)
                        && append(part)
                    {
                        break;
                    }
                }
            }
            ItemResult::Tool { .. } => {}
        }
        if text.len() > LIMIT {
            text.truncate(text.floor_char_boundary(LIMIT));
            text.push_str("\n… output truncated");
        }
        if text.trim().is_empty() {
            Self::Failed("No text available")
        } else {
            Self::Text(text)
        }
    }

    pub(crate) fn lines(&self, width: u16) -> Vec<String> {
        let text = match self {
            Self::Ready => "Press Enter to fetch output",
            Self::Loading => "Loading…",
            Self::Failed(message) => message,
            Self::Text(text) => text,
        };
        transcript::wrap(text, usize::from(width))
    }
}

fn source<'a>(model: &Model, data: &Data<'a>) -> Option<(LogId, &'a botd_client::ThreadMirror)> {
    let Status::Connected {
        log_id,
        role: Role::Operator | Role::Observer,
        ..
    } = data.status
    else {
        return None;
    };
    if data.thread?.sync != SyncState::Live {
        return None;
    }
    Some((*log_id, data.mirror(model)?))
}

fn eligible(item: &Item) -> bool {
    item.result().is_some() && crate::tasks::reach(item).is_none()
}

pub fn available(model: &Model, data: &Data) -> bool {
    source(model, data).is_some_and(|(_, m)| {
        m.stream.thread().is_some_and(|thread| {
            m.elided
                .iter()
                .any(|id| thread.item(*id).is_some_and(eligible))
        })
    })
}

pub fn selected<'a>(model: &Model, data: &Data<'a>, request: OutputRequest) -> Option<&'a Item> {
    let (log, mirror) = source(model, data)?;
    if request.log != log
        || request.thread != mirror.stream.id()
        || !mirror.elided.contains(&request.item)
    {
        return None;
    }
    mirror
        .stream
        .thread()?
        .item(request.item)
        .filter(|item| eligible(item))
}

fn omitted(mirror: &botd_client::ThreadMirror) -> impl Iterator<Item = ItemId> + '_ {
    mirror
        .stream
        .thread()
        .into_iter()
        .flat_map(botd_client::domain::Thread::items)
        .filter(|item| mirror.elided.contains(&item.id()) && eligible(item))
        .map(Item::id)
}

pub fn title(model: &Model, data: &Data, request: OutputRequest) -> Option<String> {
    let item = selected(model, data, request)?;
    let ids: Vec<_> = omitted(data.mirror(model)?).collect();
    let index = ids.iter().position(|id| *id == request.item)? + 1;
    let name: String = crate::tasks::item_line(item)
        .chars()
        .take(200)
        .map(clean)
        .collect();
    Some(format!(
        "{index}/{} {}",
        ids.len(),
        name.lines().next().unwrap_or_default()
    ))
}

pub fn act(model: &mut Model, data: &Data, action: Action) -> Option<Effect> {
    let (_, mirror) = source(model, data)?;
    if action == Action::FetchOutput {
        let Some(Overlay::Output {
            request,
            body: OutputBody::Ready | OutputBody::Failed(_),
            ..
        }) = model.overlay
        else {
            return None;
        };
        selected(model, data, request)?;
        model.output_attempt = model.output_attempt.wrapping_add(1);
        let request = OutputRequest {
            attempt: model.output_attempt,
            ..request
        };
        model.overlay = Some(Overlay::Output {
            request,
            body: OutputBody::Loading,
            scroll: 0,
        });
        return Some(Effect::FetchOutput(request));
    }
    let items: Vec<_> = omitted(mirror).collect();
    let item = if action == Action::InspectOutput {
        *items.last()?
    } else {
        let Some(Overlay::Output { request, .. }) = model.overlay else {
            return None;
        };
        let at = items.iter().position(|id| *id == request.item)?;
        *items.get(if action == Action::OlderOutput {
            at.checked_sub(1)?
        } else {
            at + 1
        })?
    };
    open(model, data, item);
    None
}

pub fn open(model: &mut Model, data: &Data, item: ItemId) {
    let Some((log, mirror)) = source(model, data) else {
        return;
    };
    let request = OutputRequest {
        thread: mirror.stream.id(),
        item,
        log,
        attempt: 0,
    };
    if selected(model, data, request).is_none() {
        return;
    }
    model.overlay = Some(Overlay::Output {
        request,
        body: OutputBody::Ready,
        scroll: 0,
    });
}
