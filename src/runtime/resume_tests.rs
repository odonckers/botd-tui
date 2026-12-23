//! Local OSC 7577 transport. Never read a real token or invoke the Rex CLI.
use super::{Data, Link, Model, ThreadId, io};
use crate::{
    Screen,
    contacts::{Opened, fixture},
};
use botd_client::{
    ShellMirror, Status, SyncState, View,
    domain::{BotId, LogId},
    protocol::{BotSummary, Role, ShellSnapshot},
};

const TOKEN: &str = "dummy-token-replace-me";
const ID: ThreadId = ThreadId::from_u128(7);

fn link() -> Link {
    Link::new(None, Some(TOKEN.into()))
}

fn standing() -> (Model, View<ShellMirror>, Status) {
    let mut model = Model::new(String::new(), (80, 24));
    model.screen = Screen::Thread(ID);
    let mut shell = ShellSnapshot::default();
    shell.bots.push(BotSummary {
        id: BotId::from_u128(1),
        name: "chief".into(),
        description: String::new(),
        standing_thread: Some(ID),
    });
    (
        model,
        View {
            sync: SyncState::Live,
            mirror: Some(ShellMirror {
                sequence: None,
                shell,
            }),
        },
        Status::Connected {
            server: "home".into(),
            log_id: LogId::from_u128(1),
            role: Role::Operator,
        },
    )
}

fn directory(model: &mut Model, status: &Status) {
    let entry = fixture::cases()[0].response.entries[0].clone();
    let thread = entry.standing_thread.unwrap();
    model.screen = Screen::Thread(thread);
    model.directory.opened = Some(Opened {
        thread,
        entry,
        address: "chief@home".parse().unwrap(),
        status: status.clone(),
        contact: None,
    });
}

// Check exactly one complete, signed frame, using only its variable timestamp.
fn expect(out: &mut Vec<u8>, args: Option<&[&str]>) {
    let frame = std::str::from_utf8(out).unwrap();
    let time = frame
        .split_once(":time=")
        .unwrap()
        .1
        .split(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let words = args.map(|a| a.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>());
    let body = crate::rex::resume_report(std::process::id(), time, words.as_deref(), TOKEN);
    assert_eq!(frame, format!("\x1b]7577;{body}\x1b\\"));
    out.clear();
}

#[test]
fn standing_directory_standing_clears_once_then_republishes() {
    let (mut model, shell, status) = standing();
    let data = Data {
        shell: &shell,
        status: &status,
        thread: None,
    };
    let mut link = link();
    let mut out = Vec::new();
    link.sync(&model, &data, &mut out);
    expect(
        &mut out,
        Some(&["botui", "attach", "--thread", &ID.to_string()]),
    );
    directory(&mut model, &status);
    link.sync(&model, &data, &mut out);
    expect(&mut out, None);
    link.sync(&model, &data, &mut out);
    link.resume(None, &mut out);
    assert_eq!(out.len(), 0);
    model.directory.opened = None;
    model.screen = Screen::Thread(ID);
    link.sync(&model, &data, &mut out);
    expect(
        &mut out,
        Some(&["botui", "attach", "--thread", &ID.to_string()]),
    );
    model.host_name = Some("lab".into());
    link.sync(&model, &data, &mut out);
    expect(
        &mut out,
        Some(&["botui", "--host=lab", "attach", "--thread", &ID.to_string()]),
    );
    link.resume(None, &mut out);
    expect(&mut out, None);
}

#[test]
fn unavailable_mirror_keeps_ownership_until_deliberate_transition() {
    let (mut model, mut shell, status) = standing();
    let mut link = link();
    let mut out = Vec::new();
    link.sync(
        &model,
        &Data {
            shell: &shell,
            status: &status,
            thread: None,
        },
        &mut out,
    );
    expect(
        &mut out,
        Some(&["botui", "attach", "--thread", &ID.to_string()]),
    );
    shell.mirror = None;
    let data = Data {
        shell: &shell,
        status: &status,
        thread: None,
    };
    link.sync(&model, &data, &mut out);
    assert_eq!(out.len(), 0);
    directory(&mut model, &status);
    link.sync(&model, &data, &mut out);
    expect(&mut out, None);
}

#[test]
fn no_unowned_clear_on_start_quit_or_after_hand_off() {
    let (mut model, shell, status) = standing();
    let data = Data {
        shell: &shell,
        status: &status,
        thread: None,
    };
    let mut out = Vec::new();
    for token in [None, Some("short".to_owned()), Some("!".repeat(22))] {
        let mut link = Link::new(None, token);
        link.sync(&model, &data, &mut out);
        link.resume(None, &mut out);
    }
    let mut fresh = link();
    let mut previous = link();
    previous.sync(&model, &data, &mut io::sink());
    previous.forget();
    directory(&mut model, &status);
    for link in [&mut previous, &mut fresh] {
        link.sync(&model, &data, &mut out);
        link.resume(None, &mut out);
    }
    assert_eq!(out.len(), 0);
}

#[test]
fn failed_output_does_not_claim_or_forget_a_record() {
    let mut link = link();
    let mut out = Vec::new();
    let mut broken = io::Cursor::new(&mut [0u8; 0][..]);
    let command = Some(vec!["botui".into()]);
    link.resume(command.clone(), &mut broken);
    link.resume(None, &mut out);
    assert_eq!(out.len(), 0);
    link.resume(command, &mut out);
    expect(&mut out, Some(&["botui"]));
    link.resume(None, &mut broken);
    link.resume(None, &mut out);
    expect(&mut out, None);
}

#[test]
fn rename_keeps_the_same_thread_and_draft_retires_the_record() {
    let (mut model, mut shell, status) = standing();
    let mut link = link();
    let mut out = Vec::new();
    for name in ["chief", "renamed"] {
        name.clone_into(&mut shell.mirror.as_mut().unwrap().shell.bots[0].name);
        let data = Data {
            shell: &shell,
            status: &status,
            thread: None,
        };
        link.sync(&model, &data, &mut out);
        link.sync(&model, &data, &mut out);
        if name == "chief" {
            expect(
                &mut out,
                Some(&["botui", "attach", "--thread", &ID.to_string()]),
            );
        } else {
            assert!(out.is_empty(), "renaming must not retarget a resume record");
        }
    }
    model.screen = Screen::Draft {
        root: String::new(),
        starting: None,
    };
    link.sync(
        &model,
        &Data {
            shell: &shell,
            status: &status,
            thread: None,
        },
        &mut out,
    );
    expect(&mut out, None);
}

#[test]
fn a_changed_authority_or_refusal_retires_resume_before_any_more_input() {
    let (model, mut shell, original) = standing();
    for replacement in [
        Status::Connected {
            server: "another".into(),
            log_id: LogId::from_u128(1),
            role: Role::Operator,
        },
        Status::Connected {
            server: "home".into(),
            log_id: LogId::from_u128(2),
            role: Role::Operator,
        },
        Status::Connected {
            server: "home".into(),
            log_id: LogId::from_u128(1),
            role: Role::Observer,
        },
        original.clone(),
    ] {
        let mut link = link();
        let mut out = Vec::new();
        let live = Data {
            shell: &shell,
            thread: None,
            status: &original,
        };
        link.sync(&model, &live, &mut out);
        out.clear();
        for current in [
            Status::Disconnected {
                reason: "offline".into(),
            },
            Status::Connecting,
            original.clone(),
        ] {
            link.check(&original, &current, &live, &mut out).unwrap();
            assert_eq!(out, Vec::<u8>::new());
        }
        if replacement == original {
            shell.sync = SyncState::Failed("private diagnostic".into());
        }
        let stale = Data {
            shell: &shell,
            thread: None,
            status: &replacement,
        };
        assert!(
            link.check(&original, &replacement, &stale, &mut out)
                .is_err()
        );
        expect(&mut out, None);
    }
}

#[test]
fn only_an_operator_requesting_a_thread_uses_management_inventory() {
    use crate::cli::Cli;
    use clap::Parser as _;

    let id = ID.to_string();
    for args in [
        vec!["botui", "--host", "nas"],
        vec!["botui", "--host", "nas", "attach", "chief"],
        vec!["botui", "--host", "nas", "attach", "chief@nas"],
        vec!["botui", "--host", "nas", "attach", "--session", &id],
    ] {
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(!super::manages_threads(
            Role::Operator,
            cli.command.as_ref()
        ));
    }

    let (mut model, view, _) = standing();
    model.host_name = Some("nas".into());
    let shell = view.mirror.unwrap().shell;
    let cli = Cli::try_parse_from(crate::rex::attach(&model, &shell, ID)).unwrap();
    assert_eq!(cli.host.as_deref(), Some("nas"));
    assert!(super::manages_threads(Role::Operator, cli.command.as_ref()));
    for role in [Role::Observer, Role::Agent, Role::Unknown] {
        assert!(!super::manages_threads(role, cli.command.as_ref()));
    }
}
