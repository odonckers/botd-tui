//! Transient contact projection. Never use the management inventory as a directory.
//! Only the active host has a live directory. A private result belongs to one open conversation.
use botd_client::domain::{Address, BotId, LogId, ThreadId};
pub(crate) use botd_client::protocol::ContactEntry as Entry;
use botd_client::protocol::Role;
use botd_client::{Status, SyncState};

use crate::view::{Pick, PickerRow, clip};
use crate::{Data, Model};

/// A guard against a changed picker row. Neither a display name nor a log
/// identifier is a durable host identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub host: String,
    pub log: LogId,
    pub bot: BotId,
    pub address: Address,
    pub thread: ThreadId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Intent {
    Public(Target),
    Exact(Address),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub target: Intent,
    pub write: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Opened {
    pub entry: Entry,
    pub address: Address,
    pub thread: ThreadId,
    pub contact: Option<botd_client::Contact>,
    pub status: Status,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Directory {
    pub refresh: bool,
    pub rows: Option<Result<Vec<Entry>, &'static str>>,
    pub intent: Option<Selection>,
    pub opened: Option<Opened>,
    pub problem: Option<&'static str>,
}

#[cfg(test)]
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

struct HostView<'a> {
    label: &'a str,
    server: Option<&'a str>,
    directory: Result<(LogId, &'a [Entry]), &'static str>,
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
                (SyncState::Live, _) => model
                    .directory
                    .rows
                    .as_ref()
                    .map_or(Err("refreshing"), |result| {
                        result.as_deref().map_err(|e| *e)
                    })
                    .map(|entries| (*log_id, entries)),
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
pub(crate) fn visible<'a>(model: &'a Model, data: &Data) -> &'a [Entry] {
    if data.shell.sync != SyncState::Live
        || !matches!(
            data.status,
            Status::Connected {
                role: Role::Operator | Role::Observer,
                ..
            }
        )
    {
        return &[];
    }
    if model.overlay.is_none()
        && let Some(opened) = &model.directory.opened
        && model.thread() == Some(opened.thread)
        && data.status == &opened.status
    {
        return std::slice::from_ref(&opened.entry);
    }
    if !model.in_contacts() {
        return &[];
    }
    model
        .directory
        .rows
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map_or(&[], Vec::as_slice)
}

pub(crate) fn operator(status: &Status) -> bool {
    matches!(
        status,
        Status::Connected {
            role: Role::Operator,
            ..
        }
    )
}

/// Only offer a shortcut for an actionable row or an explicit exact lookup.
pub(crate) fn can_write(model: &Model, data: &Data) -> bool {
    let Some(crate::Overlay::Picker(picker)) = &model.overlay else {
        return false;
    };
    model.in_contacts()
        && operator(data.status)
        && active(model, data).directory.is_ok()
        && model.directory.intent.is_none()
        && model.directory.problem.is_none()
        && (model
            .seen_contacts
            .get(picker.selected)
            .is_some_and(Option::is_some)
            || picker
                .query
                .trim()
                .parse::<Address>()
                .is_ok_and(|a| !a.is_daemon()))
}

pub(crate) fn choose(model: &mut Model, data: &Data, index: usize, query: &str) {
    if !matches!(data.status, Status::Connected { .. }) || data.shell.sync != SyncState::Live {
        return;
    }
    if let Some(Err(reason)) = model.directory.rows {
        model.directory.problem = Some(reason);
        return;
    }
    let mut problem = "contact changed · reopen";
    model.directory.intent = if query.contains('@') {
        problem = "use bot@server";
        query
            .trim()
            .parse::<Address>()
            .ok()
            .filter(|a| !a.is_daemon())
            .map(Intent::Exact)
    } else {
        let current = rows(model, data, query).into_iter().nth(index);
        match current.map(|r| r.pick) {
            Some(Pick::Contact(Some(target)))
                if model.seen_contacts.get(index) == Some(&Some(target.clone())) =>
            {
                Some(Intent::Public(target))
            }
            _ => None,
        }
    }
    .map(|target| Selection {
        target,
        write: false,
    });
    model.directory.problem = model.directory.intent.is_none().then_some(problem);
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
        Ok((_, [])) => return disabled("no bots"),
        Ok(view) => view,
    };
    for bot in *entries {
        let name = clean(bot.name.as_str());
        let server = clean(host.server.unwrap_or(host.label));
        let address = format!("{name}@{server}");
        if !format!("{label} {address}").to_lowercase().contains(query) {
            continue;
        }
        let Ok(parsed) = address.parse() else {
            continue;
        };
        let pick = bot.standing_thread.map(|t| Target {
            address: parsed,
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

pub(crate) fn rows(model: &Model, data: &Data, query: &str) -> Vec<PickerRow> {
    let mut rows = Vec::new();
    let query = query.trim().to_lowercase();
    let width = model.size.0.saturating_sub(4).min(62);
    let current = active(model, data);
    let active = current.label;
    if let Some(label) = model
        .directory
        .problem
        .or_else(|| model.directory.intent.as_ref().map(|_| "checking contact…"))
    {
        return vec![PickerRow {
            label: label.to_owned(),
            detail: String::new(),
            pick: Pick::Contact(None),
        }];
    }
    if current.directory.is_err() {
        project(&current, "", width, &mut rows);
        if !query.is_empty() {
            return rows;
        }
    } else if query.contains('@') {
        return vec![PickerRow {
            label: "Enter · open exact address".to_owned(),
            detail: String::new(),
            pick: Pick::Contact(None),
        }];
    } else {
        project(&current, &query, width, &mut rows);
    }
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
    if rows.is_empty() {
        rows.push(PickerRow {
            label: "no match · use bot@server".into(),
            detail: String::new(),
            pick: Pick::Contact(None),
        });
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

    fn with_picker(check: impl FnOnce(&mut Model, &Data)) {
        let mut model = Model::new(String::new(), (40, 20));
        model.overlay = Some(crate::Overlay::Picker(crate::Picker {
            list: crate::List::Contacts,
            ..crate::Picker::default()
        }));
        model.directory.rows = Some(Ok(chief(ThreadId::from_u128(1))));
        let shell = botd_client::View {
            sync: SyncState::Live,
            mirror: None,
        };
        let status = Status::Connected {
            server: "home".into(),
            log_id: LogId::from_u128(3),
            role: Role::Operator,
        };
        let data = Data {
            shell: &shell,
            thread: None,
            status: &status,
        };
        crate::update(&mut model, crate::Event::Changed, &data);
        check(&mut model, &data);
    }

    fn tab() -> crate::Event {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        crate::Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
    }

    #[test]
    fn write_follows_only_the_selected_lookup() {
        with_picker(|model, data| {
            assert!(
                crate::view::bar_entries(model, data)
                    .iter()
                    .any(|e| e.key == "tab" && e.label == "write")
            );
            assert_eq!(
                crate::update(model, tab(), data),
                Vec::<crate::Effect>::new()
            );
            assert!(matches!(
                model.directory.intent,
                Some(Selection {
                    target: Intent::Public(_),
                    write: true
                })
            ));
            crate::update(model, crate::Event::Paste("hidden@home".into()), data);
            assert!(model.directory.intent.is_none());
            crate::update(model, tab(), data);
            assert!(
                matches!(&model.directory.intent,Some(Selection {target: Intent::Exact(a), write:true}) if a.to_string()=="hidden@home")
            );
            assert!(model.in_contacts());
        });
    }

    #[test]
    fn unavailable_or_read_only_contacts_never_offer_tab() {
        with_picker(|model, data| {
            for status in [
                Status::Disconnected {
                    reason: "fixture".into(),
                },
                Status::Connecting,
                Status::Connected {
                    server: "home".into(),
                    log_id: LogId::from_u128(3),
                    role: Role::Observer,
                },
                Status::Connected {
                    server: "home".into(),
                    log_id: LogId::from_u128(3),
                    role: Role::Unknown,
                },
            ] {
                let restricted = Data {
                    status: &status,
                    ..*data
                };
                assert!(!can_write(model, &restricted));
                crate::update(model, tab(), &restricted);
                assert!(model.directory.intent.is_none() && model.in_contacts());
            }
        });
    }

    #[test]
    fn stale_tap_does_not_follow_a_replaced_standing_thread() {
        with_picker(|model, data| {
            choose(model, data, 0, "");
            assert!(matches!(
                model.directory.intent,
                Some(Selection {
                    target: Intent::Public(_),
                    write: false
                })
            ));
            model.directory.intent = None;
            model.directory.rows = Some(Ok(chief(ThreadId::from_u128(9))));
            choose(model, data, 0, "");
            assert!(model.directory.intent.is_none());
        });
    }

    #[test]
    fn exact_input_is_explicit_and_private_results_never_enter_search() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        with_picker(|model, data| {
            crate::update(model, crate::Event::Paste("hidden@home".into()), data);
            assert!(model.directory.intent.is_none());
            let key = |code| crate::Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
            crate::update(model, key(KeyCode::Enter), data);
            assert!(
                matches!(&model.directory.intent,Some(Selection {target: Intent::Exact(a), write: false}) if a.to_string()=="hidden@home")
            );
            crate::update(model, key(KeyCode::Backspace), data);
            assert!(model.directory.intent.is_none());
            assert!(
                !rows(model, data, "hid")
                    .iter()
                    .any(|row| row.label.contains("hidden"))
            );
        });
    }

    #[test]
    fn cached_rows_are_labeled_and_never_substitute_for_an_unsupported_directory() {
        with_picker(|model, data| {
            model.directory.refresh = true;
            let mut terminal = Terminal::new(TestBackend::new(40, 20)).unwrap();
            terminal
                .draw(|frame| crate::view::render(frame, model, data))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect();
            assert!(text.contains("cached") && text.contains("chief@home"));
            model.directory.rows = Some(Err("directory unsupported"));
            let unavailable = rows(model, data, "hidden@home");
            assert!(unavailable[0].label.contains("unsupported"));
            choose(model, data, 0, "hidden@home");
            assert!(model.directory.intent.is_none());
        });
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
            let studio = chief(first);
            let nas = chief(second);
            let views = [
                HostView {
                    label: "studio",
                    server: Some("studio"),
                    directory: Ok((LogId::from_u128(1), &studio)),
                },
                HostView {
                    label: "nas",
                    server: Some("nas"),
                    directory: Ok((LogId::from_u128(2), &nas)),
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
