//! Transient contact projection. Never use the management inventory as a directory.
//! No public binding until the pinned SDK supports `session_contacts` and revalidation.
use botd_client::domain::{BotId, LogId, ThreadId};
use botd_client::protocol::Role;
use botd_client::{Status, SyncState};

use crate::view::{Pick, PickerRow, clip};
use crate::{Data, Model};

/// A guard against a changed picker row. Neither a display name nor a log
/// identifier is a durable host identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    host: String,
    log: LogId,
    bot: BotId,
    pub thread: ThreadId,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct Entry {
    pub id: BotId,
    pub name: String,
    pub standing_thread: Option<ThreadId>,
    #[serde(default)]
    pub avatar: Option<String>,
}

#[cfg(any(test, all(debug_assertions, botui_contact_fixture)))]
pub(crate) mod fixture {
    use super::Entry;

    #[derive(serde::Deserialize)]
    pub struct Response {
        pub kind: String,
        pub entries: Vec<Entry>,
    }

    #[derive(serde::Deserialize)]
    pub struct Example {
        pub case: String,
        pub request: serde_json::Value,
        pub response: Response,
        #[cfg(test)]
        pub reduced_motion: bool,
        #[cfg(test)]
        pub expected_without_poster: String,
    }

    pub fn cases() -> &'static [Example] {
        #[derive(serde::Deserialize)]
        struct File {
            cases: Vec<Example>,
        }
        static FILE: std::sync::OnceLock<File> = std::sync::OnceLock::new();
        &FILE
            .get_or_init(|| {
                serde_json::from_str(include_str!("../tests/fixtures/botline-avatar-cases.json"))
                    .unwrap()
            })
            .cases
    }
}

#[cfg(all(debug_assertions, botui_contact_fixture))]
fn directory(data: &Data) -> Result<Vec<Entry>, &'static str> {
    // The disposable daemon assigns random IDs. Bind just the synthetic
    // public fixture to its generated chief for end-to-end UI exercises.
    let shell = data.shell().ok_or("syncing")?;
    let public = fixture::cases()
        .iter()
        .find(|case| {
            case.case == "public"
                && case.request["method"] == "list_contacts"
                && case.response.kind == "contacts"
        })
        .ok_or("directory unavailable")?;
    let mut entries = public.response.entries.clone();
    for entry in &mut entries {
        let bot = shell
            .bots
            .iter()
            .find(|b| b.name == entry.name)
            .ok_or("directory unavailable")?;
        entry.id = bot.id;
        entry.standing_thread = bot.standing_thread;
    }
    Ok(entries)
}

#[cfg(not(all(debug_assertions, botui_contact_fixture)))]
fn directory(_: &Data) -> Result<Vec<Entry>, &'static str> {
    Err("directory unavailable")
}

struct HostView<'a> {
    label: &'a str,
    server: Option<&'a str>,
    directory: Result<(LogId, Vec<Entry>), &'static str>,
}

fn active<'a>(model: &'a Model, data: &'a Data) -> HostView<'a> {
    let alias = model.host_name.as_deref();
    let (label, shell) = match data.status {
        Status::Disconnected { .. } => (alias.unwrap_or("current host"), Err("offline")),
        Status::Connecting => (alias.unwrap_or("current host"), Err("connecting")),
        Status::Connected {
            server,
            log_id,
            role,
        } => {
            let state = match (&data.shell.sync, role) {
                (_, Role::Agent | Role::Unknown) | (SyncState::Failed(_), _) => Err("no access"),
                (SyncState::Stale, _) => Err("offline"),
                (SyncState::Syncing, _) => Err("syncing"),
                (SyncState::Live, _) => directory(data).map(|entries| (*log_id, entries)),
            };
            (alias.unwrap_or(server), state)
        }
    };
    HostView {
        label,
        server: match data.status {
            Status::Connected { server, .. } => Some(server),
            _ => None,
        },
        directory: shell,
    }
}

/// Only entries from this live directory may decorate a standing thread.
pub(crate) fn visible(model: &Model, data: &Data) -> Vec<Entry> {
    active(model, data)
        .directory
        .map(|(_, entries)| entries)
        .unwrap_or_default()
}

pub(crate) fn clean(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn project(host: &HostView, query: &str, width: u16, rows: &mut Vec<PickerRow>) {
    let label = clean(host.label);
    let mut disabled = |reason: &str| {
        let text = format!("{reason} · {label}");
        if text.to_lowercase().contains(query) {
            rows.push(PickerRow {
                label: text,
                detail: String::new(),
                pick: Pick::Contact(None),
            });
        }
    };
    let (log, entries) = match &host.directory {
        Err(reason) => return disabled(reason),
        Ok((_, entries)) if entries.is_empty() => return disabled("no bots"),
        Ok(view) => view,
    };
    for bot in entries {
        let name = clean(&bot.name);
        let server = clean(host.server.unwrap_or(host.label));
        let address = format!("{name}@{server}");
        if !format!("{label} {address}").to_lowercase().contains(query) {
            continue;
        }
        let pick = bot.standing_thread.map(|t| Target {
            host: host.label.to_owned(),
            log: *log,
            bot: bot.id,
            thread: t,
        });
        let prefix = if pick.is_none() { "no thread · " } else { "" };
        let alias = if label == server {
            String::new()
        } else {
            format!("{label} · ")
        };
        let room = width
            .saturating_sub(crate::view::text_width(prefix) + crate::view::text_width(&address));
        rows.push(PickerRow {
            label: format!("{prefix}{}{address}", clip(&alias, room)),
            detail: String::new(),
            pick: Pick::Contact(pick),
        });
    }
}

/// A projected target may be used only on the client that supplied it.
pub(crate) fn resolve(
    model: &Model,
    data: &Data,
    index: usize,
    target: &Target,
) -> Option<ThreadId> {
    let host = active(model, data);
    let (log, entries) = host.directory.ok()?;
    if host.label != target.host
        || log != target.log
        || model.seen_contacts.get(index)?.as_ref()? != target
    {
        return None;
    }
    entries
        .iter()
        .find(|e| e.id == target.bot)?
        .standing_thread
        .filter(|id| *id == target.thread)
}

pub(crate) fn rows(model: &Model, data: &Data, query: &str) -> Vec<PickerRow> {
    let mut rows = Vec::new();
    let query = query.trim().to_lowercase();
    let width = model.size.0.saturating_sub(4).min(62);
    let current = active(model, data);
    let active = current.label;
    project(&current, &query, width, &mut rows);
    for label in &model.known_hosts {
        if label != active {
            project(
                &HostView {
                    label,
                    server: None,
                    directory: Err("not connected"),
                },
                &query,
                width,
                &mut rows,
            );
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn chief(thread: ThreadId) -> Vec<Entry> {
        let mut entries = fixture::cases()[0].response.entries.clone();
        entries[0].standing_thread = Some(thread);
        entries
    }

    #[test]
    fn directory_does_not_include_exact_results() {
        let mut listed = Vec::new();
        for case in fixture::cases() {
            assert_ne!(case.case, "");
            assert_eq!(case.response.kind, "contacts");
            if case.request["method"] == "list_contacts" {
                listed.extend(
                    case.response
                        .entries
                        .iter()
                        .map(|entry| entry.name.as_str()),
                );
            }
        }
        assert_eq!(listed, ["chief"]);
    }

    #[test]
    fn two_authorized_directories_and_two_unavailable_hosts_share_a_picker() {
        let first = ThreadId::from_u128(11);
        let second = ThreadId::from_u128(12);
        for width in [40, 120] {
            let views = [
                HostView {
                    label: "studio",
                    server: Some("studio"),
                    directory: Ok((LogId::from_u128(1), chief(first))),
                },
                HostView {
                    label: "nas",
                    server: Some("nas"),
                    directory: Ok((LogId::from_u128(2), chief(second))),
                },
                HostView {
                    label: "laptop",
                    server: Some("laptop"),
                    directory: Err("offline"),
                },
                HostView {
                    label: "visitor",
                    server: Some("visitor"),
                    directory: Err("untrusted"),
                },
            ];
            let mut rows = Vec::new();
            for host in views {
                project(&host, "", width, &mut rows);
            }
            let mut terminal = Terminal::new(TestBackend::new(width, 4)).unwrap();
            terminal
                .draw(|frame| {
                    crate::view::draw_rows(frame, &crate::Picker::default(), frame.area(), &rows);
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            for (y, expected) in [
                "chief@studio",
                "chief@nas",
                "offline · laptop",
                "untrusted · visitor",
            ]
            .into_iter()
            .enumerate()
            {
                let line: String = (0..width)
                    .map(|x| buffer[(x, u16::try_from(y).unwrap())].symbol())
                    .collect();
                assert!(line.starts_with(expected), "{line}");
            }
            for (i, label, id) in [(0, "studio", first), (1, "nas", second)] {
                let Pick::Contact(Some(target)) = &rows[i].pick else {
                    panic!()
                };
                assert_eq!((target.host.as_str(), target.thread), (label, id));
            }
            assert!(rows[2..].iter().all(|r| r.pick == Pick::Contact(None)));
        }
    }
}
