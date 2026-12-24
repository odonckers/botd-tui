//! The TUI driven by keys and taps and drawn to a test terminal, against
//! hand-built mirrors of a server's state.

use std::collections::BTreeMap;

use botd_client::domain::{
    ApprovalAction, Attention, ClosedStatus, DecisionAnswer, DecisionId, DecisionKind,
    HarnessContent, ItemId, ItemOutcome, LogId, ModelId, ModelSelection, PermissionMode, ProfileId,
    ProjectId, RequestAnswer, RequestDetails, RequestId, RequestOption, ThreadEvent, ThreadId,
    ThreadStream, Timestamp, TurnCheckpoint, TurnId, TurnOutcome, UserMessage,
};
use botd_client::protocol::{
    AgentDecision, Decision, ProjectSummary, Role, ShellSnapshot, ThreadStatus, ThreadSummary,
};
use botd_client::{ShellMirror, Status, Streaming, SyncState, ThreadMirror, View};
use botd_tui::{Command, Data, Effect, Event, Host, Model, Screen};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::Color;

const HOME: &str = "/work/demo";
const THREAD: ThreadId = ThreadId::from_u128(10);
const PROJECT: ProjectId = ProjectId::from_u128(20);
const TURN: TurnId = TurnId::from_u128(30);
const REQUEST: RequestId = RequestId::from_u128(40);
const SECOND: RequestId = RequestId::from_u128(41);
const OTHER: ThreadId = ThreadId::from_u128(11);

fn model_selection() -> ModelSelection {
    ModelSelection {
        model: ModelId("sonnet".to_owned()),
        options: BTreeMap::new(),
    }
}

fn profile() -> ProfileId {
    ProfileId("claude".to_owned())
}

/// The TUI with the server state it reads, as the runtime holds them.
struct Ui {
    model: Model,
    shell: View<ShellMirror>,
    thread: Option<View<ThreadMirror>>,
    status: Status,
    effects: Vec<Effect>,
}

impl Ui {
    fn new(width: u16, height: u16) -> Self {
        Self {
            model: Model::new(HOME.to_owned(), (width, height)),
            shell: View {
                sync: SyncState::Live,
                mirror: Some(ShellMirror {
                    sequence: None,
                    shell: ShellSnapshot::default(),
                }),
            },
            thread: None,
            status: Status::Connected {
                server: "botd".to_owned(),
                log_id: LogId::from_u128(1),
                role: Role::Operator,
            },
            effects: Vec::new(),
        }
    }

    fn send(&mut self, event: Event) {
        let data = Data {
            shell: &self.shell,
            thread: self.thread.as_ref(),
            status: &self.status,
        };
        let effects = botd_tui::update(&mut self.model, event, &data);
        self.effects.extend(effects);
    }

    /// Types keys: plain characters, or `<enter>`, `<esc>`, `<tab>`,
    /// `<c-x>` for control-x.
    fn keys(&mut self, keys: &str) {
        let mut rest = keys;
        while !rest.is_empty() {
            let (key, next) = if let Some(after) = rest.strip_prefix('<') {
                let end = after.find('>').expect("closed key name");
                let name = &after[..end];
                let key = match name {
                    "enter" => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                    "esc" => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                    "tab" => KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                    "bs" => KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                    "home" => KeyEvent::new(KeyCode::Home, KeyModifiers::NONE),
                    "end" => KeyEvent::new(KeyCode::End, KeyModifiers::NONE),
                    "up" => KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                    "down" => KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                    "s-enter" => KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
                    "a-enter" => KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT),
                    _ => {
                        let c = name.strip_prefix("c-").expect("known key name");
                        KeyEvent::new(
                            KeyCode::Char(c.chars().next().unwrap()),
                            KeyModifiers::CONTROL,
                        )
                    }
                };
                (key, &after[end + 1..])
            } else {
                let c = rest.chars().next().unwrap();
                let mods = if c.is_uppercase() {
                    KeyModifiers::SHIFT
                } else {
                    KeyModifiers::NONE
                };
                (KeyEvent::new(KeyCode::Char(c), mods), &rest[c.len_utf8()..])
            };
            self.send(Event::Key(key));
            rest = next;
        }
    }

    fn tap(&mut self, x: u16, y: u16) {
        self.send(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }));
    }

    /// Taps the place [`find`](Self::find) finds `text`.
    fn tap_text(&mut self, text: &str) {
        let (x, y) = self
            .find(text)
            .unwrap_or_else(|| panic!("{text:?} is not on screen:\n{}", self.screen()));
        self.tap(x, y);
    }

    fn terminal(&self) -> Terminal<TestBackend> {
        let (width, height) = self.model.size;
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let data = Data {
            shell: &self.shell,
            thread: self.thread.as_ref(),
            status: &self.status,
        };
        terminal
            .draw(|frame| botd_tui::render(frame, &self.model, &data))
            .unwrap();
        terminal
    }

    fn rows(&self) -> Vec<String> {
        let terminal = self.terminal();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    fn screen(&self) -> String {
        self.rows().join("\n")
    }

    /// What the TUI would tell its terminal now.
    fn wanted(&self) -> botd_tui::Wanted {
        let data = Data {
            shell: &self.shell,
            thread: self.thread.as_ref(),
            status: &self.status,
        };
        botd_tui::wanted(&self.model, &data)
    }

    /// Where `text` is first drawn, from the bottom: the options bar wins
    /// over the same words in the conversation.
    fn find(&self, text: &str) -> Option<(u16, u16)> {
        self.rows().iter().enumerate().rev().find_map(|(y, row)| {
            let at = row.find(text)?;
            let x = row[..at].chars().count();
            Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?))
        })
    }

    fn shows(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    fn with_session(&mut self, events: &[ThreadEvent]) {
        let shell = &mut self.shell.mirror.as_mut().unwrap().shell;
        shell.projects = vec![ProjectSummary {
            id: PROJECT,
            title: "demo".to_owned(),
            root: HOME.to_owned(),
            created_at: Timestamp(0),
        }];
        shell.threads = vec![ThreadSummary {
            id: THREAD,
            project: PROJECT,
            title: "say hi".to_owned(),
            profile: profile(),
            model: model_selection(),
            permission_mode: PermissionMode::ApprovalRequired,
            tools: botd_client::domain::Tools::all(),
            origin: botd_client::domain::ThreadOrigin::Session,
            bot: None,
            task: None,
            parent: None,
            status: ThreadStatus::Running,
            archived: false,
            turns: 1,
            queued_turns: 0,
            open_decisions: 0,
            created_at: Timestamp(0),
            last_activity_at: Timestamp(0),
        }];
        self.set_thread(events, Vec::new());
    }

    fn set_thread(&mut self, events: &[ThreadEvent], streaming: Vec<Streaming>) {
        self.replace_thread(events, streaming);
        self.send(Event::Changed);
    }

    /// Replaces the thread's mirror without telling the update function,
    /// as when a key is read before the change that came first.
    fn replace_thread(&mut self, events: &[ThreadEvent], streaming: Vec<Streaming>) {
        let mut stream = ThreadStream::new(THREAD);
        for event in events {
            stream.apply(event, Timestamp(0)).unwrap();
        }
        self.thread = Some(View {
            sync: SyncState::Live,
            mirror: Some(ThreadMirror {
                sequence: None,
                stream,
                elided: std::collections::BTreeSet::new(),
                streaming,
            }),
        });
    }
}

fn created() -> ThreadEvent {
    ThreadEvent::ThreadCreated {
        spec: botd_client::domain::ThreadSpec {
            project: PROJECT,
            title: "say hi".to_owned(),
            profile: profile(),
            model: model_selection(),
            permission_mode: PermissionMode::ApprovalRequired,
            tools: botd_client::domain::Tools::all(),
            origin: botd_client::domain::ThreadOrigin::Session,
            ..botd_client::domain::ThreadSpec::for_test()
        },
        role: botd_client::domain::ThreadRole::Session,
    }
}

fn running(prompt: &str) -> Vec<ThreadEvent> {
    vec![
        created(),
        ThreadEvent::TurnQueued {
            turn: TURN,
            item: ItemId::from_u128(1),
            message: UserMessage {
                text: prompt.to_owned(),
                attachments: Vec::new(),
            },
            carries: None,
            hops: botd_client::domain::Hops::ZERO,
        },
        ThreadEvent::TurnStarting {
            turn: TURN,
            profile: profile(),
            model: model_selection(),
            permission_mode: PermissionMode::ApprovalRequired,
        },
        ThreadEvent::TurnRunning { turn: TURN },
    ]
}

fn reply(text: &str) -> Vec<ThreadEvent> {
    vec![
        ThreadEvent::ItemRecorded {
            turn: TURN,
            item: ItemId::from_u128(2),
            content: HarnessContent::AssistantMessage {
                text: text.to_owned(),
            },
            outcome: Some(ItemOutcome {
                status: ClosedStatus::Completed,
                result: None,
            }),
        },
        ThreadEvent::TurnFinishing {
            turn: TURN,
            outcome: TurnOutcome::Completed,
        },
        ThreadEvent::TurnSettled {
            turn: TURN,
            checkpoint: TurnCheckpoint::NotCaptured,
        },
    ]
}

fn approval() -> ThreadEvent {
    let option = |id: &str, label: &str| RequestOption {
        id: id.to_owned(),
        label: label.to_owned(),
        description: None,
    };
    ThreadEvent::RequestOpened {
        turn: TURN,
        request: REQUEST,
        details: RequestDetails::Approval {
            action: ApprovalAction::Command,
            summary: "ls -la".to_owned(),
            options: vec![option("allow", "Allow"), option("deny", "Deny")],
        },
    }
}

/// Starts a session from the picker with `prompt` and returns the effect.
fn start_session(ui: &mut Ui, prompt: &str) {
    ui.keys("<enter>");
    ui.keys(prompt);
    ui.keys("<enter>");
}

#[test]
fn a_session_starts_from_the_picker_and_streams_its_reply() {
    let mut ui = Ui::new(120, 30);
    assert!(ui.shows("Sessions"), "{}", ui.screen());
    assert!(ui.shows("+ New session in demo"), "{}", ui.screen());

    start_session(&mut ui, "say hi");
    assert_eq!(
        ui.effects,
        [Effect::Start {
            root: HOME.to_owned(),
            selection: None,
            title: "say hi".to_owned(),
            prompt: "say hi".to_owned(),
        }]
    );
    assert!(ui.shows("starting the session…"), "{}", ui.screen());

    ui.send(Event::Started {
        root: HOME.to_owned(),
        thread: THREAD,
    });
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    ui.with_session(&running("say hi"));
    ui.set_thread(
        &running("say hi"),
        vec![Streaming {
            turn: TURN,
            item: ItemId::from_u128(2),
            channel: botd_client::domain::DeltaChannel::AssistantText,
            text: "hel".to_owned(),
        }],
    );
    assert!(ui.shows("user │ say hi"), "{}", ui.screen());
    assert!(ui.shows("hel"), "{}", ui.screen());
    assert!(ui.shows("working…"), "{}", ui.screen());
    assert!(
        ui.shows("Decisions"),
        "the task pane is on the right when wide"
    );

    let mut events = running("say hi");
    events.extend(reply("hello there"));
    ui.set_thread(&events, Vec::new());
    assert!(ui.shows("hello there"), "{}", ui.screen());
    assert!(!ui.shows("working…"), "{}", ui.screen());
}

#[test]
fn a_message_sent_in_a_session_goes_to_its_thread() {
    let mut ui = Ui::new(100, 24);
    let mut events = running("say hi");
    events.extend(reply("hello there"));
    ui.with_session(&events);
    ui.keys("<down><enter>");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD), "{}", ui.screen());
    ui.keys("ithanks<enter>");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Message("thanks".to_owned()),
        }]
    );
}

#[test]
fn a_permission_prompt_is_answered_in_place_by_key_or_tap() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>i");
    assert_eq!(
        ui.model.focus,
        botd_tui::Focus::Composer(botd_tui::Mode::Insert)
    );

    let mut events = running("list files");
    events.push(approval());
    ui.set_thread(&events, Vec::new());
    assert!(ui.shows("Allow this command?"), "{}", ui.screen());
    assert!(ui.shows("ls -la"), "{}", ui.screen());
    assert_eq!(
        ui.model.focus,
        botd_tui::Focus::Transcript,
        "an open request takes focus from an empty composer"
    );

    ui.keys("1");
    let answer = |option: &str| Effect::Send {
        thread: THREAD,
        command: Command::Answer {
            request: REQUEST,
            answer: RequestAnswer::Choose {
                option: option.to_owned(),
            },
        },
    };
    assert_eq!(ui.effects, [answer("allow")]);

    ui.keys("21");
    assert_eq!(ui.effects, [answer("allow")]);
    assert!(ui.shows("Submitting"), "{}", ui.screen());
    assert!(!ui.shows("2 Deny"));
}

#[test]
fn a_tapped_denial_survives_refresh_and_uncertainty_until_the_next_request() {
    let mut ui = Ui::new(100, 30);
    let mut events = running("list files");
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>");
    ui.tap_text("2 Deny");
    ui.set_thread(&events, Vec::new());
    ui.keys("1");
    ui.send(Event::AnswerFailed {
        thread: THREAD,
        request: REQUEST,
        unknown: true,
        reason: "disconnected".into(),
    });
    ui.keys("1");
    assert!(ui.shows("Outcome unknown"), "{}", ui.screen());
    let deny = RequestAnswer::Choose {
        option: "deny".into(),
    };
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Answer {
                request: REQUEST,
                answer: deny.clone()
            }
        }]
    );
    events.push(ThreadEvent::RequestResolved {
        turn: TURN,
        request: REQUEST,
        resolution: botd_client::domain::RequestResolution::Answered { answer: deny },
    });
    let ThreadEvent::RequestOpened { details, .. } = approval() else {
        unreachable!()
    };
    events.push(ThreadEvent::RequestOpened {
        turn: TURN,
        request: SECOND,
        details,
    });
    ui.set_thread(&events, Vec::new());
    assert!(!ui.shows("Outcome unknown"));
    ui.send(Event::Key(KeyEvent::new_with_kind(
        KeyCode::Char('1'),
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    )));
    assert_eq!(ui.effects.len(), 1, "a held key answered a fresh approval");
    ui.tap_text("1 Allow");
    assert_eq!(
        ui.effects[1..],
        [Effect::Send {
            thread: THREAD,
            command: Command::Answer {
                request: SECOND,
                answer: RequestAnswer::Choose {
                    option: "allow".into()
                }
            }
        }]
    );
}

#[test]
fn repeating_a_digit_still_types_in_the_composer() {
    let mut ui = Ui::new(100, 30);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>i1");
    ui.send(Event::Key(KeyEvent::new_with_kind(
        KeyCode::Char('1'),
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    )));
    assert_eq!(ui.model.draft().unwrap().text, "11");
}

#[test]
fn only_a_confirmed_failure_for_this_request_unlocks_retry() {
    let mut ui = Ui::new(100, 30);
    let mut events = running("list files");
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>2");
    for request in [SECOND, REQUEST] {
        ui.send(Event::AnswerFailed {
            thread: THREAD,
            request,
            unknown: false,
            reason: "not sent".into(),
        });
        ui.keys("2");
        assert_eq!(ui.effects.len(), if request == REQUEST { 2 } else { 1 });
    }
    assert_eq!(ui.effects[0], ui.effects[1]);
}

#[test]
fn at_forty_columns_every_pane_opens_from_the_options_bar() {
    let mut ui = Ui::new(40, 20);
    let mut events = running("say hi");
    events.extend(reply("hello there, this reply wraps at phone width"));
    ui.with_session(&events);
    ui.keys("<esc>");
    ui.tap_text("sessions");
    assert!(ui.shows("Sessions"), "{}", ui.screen());
    ui.tap_text("say hi");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    assert!(
        !ui.shows("Decisions"),
        "no task pane beside the conversation"
    );
    assert!(ui.shows("hello there"), "{}", ui.screen());

    ui.tap_text("tasks");
    assert!(ui.shows("Decisions"), "{}", ui.screen());
    ui.tap_text("tasks");
    assert!(!ui.shows("Decisions"), "{}", ui.screen());
    ui.keys("t");
    assert!(ui.shows("Decisions"), "{}", ui.screen());
    ui.keys("<esc>");
    assert!(
        !ui.shows("Decisions"),
        "esc closes the task pane over the conversation"
    );

    ui.tap_text("keys");
    assert!(ui.shows("Keys"), "{}", ui.screen());
    ui.keys("<esc>");
    assert!(ui.shows("write"), "{}", ui.screen());
}

#[test]
fn the_help_screen_lists_actions_from_the_table() {
    let mut ui = Ui::new(100, 60);
    ui.keys("<esc>?");
    for spec in botd_tui::ACTIONS.iter().take(10) {
        assert!(ui.shows(spec.description), "{}\n{}", spec.name, ui.screen());
    }
}

#[test]
fn vim_motions_scroll_the_conversation() {
    let mut ui = Ui::new(80, 12);
    let long = (1..=40)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut events = running("count");
    events.extend(reply(&long));
    ui.with_session(&events);
    ui.keys("<down><enter>");
    assert!(ui.shows("line 40"), "{}", ui.screen());
    ui.keys("5k");
    assert!(!ui.shows("line 40"), "{}", ui.screen());
    assert!(ui.shows("line 35"), "{}", ui.screen());
    ui.keys("gg");
    assert!(ui.shows("user │ count"), "{}", ui.screen());
    ui.keys("G");
    assert!(ui.shows("line 40"), "{}", ui.screen());
}

#[test]
fn the_composer_has_a_normal_mode_with_motions() {
    let mut ui = Ui::new(80, 12);
    ui.keys("<enter>hello world<esc>0x");
    assert!(ui.shows("› ello world"), "{}", ui.screen());
    ui.keys("A!<esc>");
    assert!(ui.shows("› ello world!"), "{}", ui.screen());
    // Esc in normal mode stays in the composer; the pane prefix leaves it.
    ui.keys("<esc>");
    assert_eq!(
        ui.model.focus,
        botd_tui::Focus::Composer(botd_tui::Mode::Normal)
    );
    ui.keys("<c-x>k");
    assert_eq!(ui.model.focus, botd_tui::Focus::Transcript);
}

#[test]
fn nothing_is_drawn_in_a_color_of_its_own() {
    let mut ui = Ui::new(120, 30);
    let mut events = running("list files");
    events.push(approval());
    ui.with_session(&events);
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.decisions.push(Decision {
        request: REQUEST,
        thread: THREAD,
        project: PROJECT,
        turn: TURN,
        details: match approval() {
            ThreadEvent::RequestOpened { details, .. } => details,
            _ => unreachable!(),
        },
        task: None,
        raised_at: Timestamp(0),
    });
    let mut colored = false;
    for keys in [
        "",
        "<down><enter>",
        "?",
        "<esc>p",
        "<esc>iabc<esc>v",
        "<c-x>",
    ] {
        ui.keys(keys);
        let terminal = ui.terminal();
        for cell in terminal.backend().buffer().content() {
            for color in [cell.fg, cell.bg] {
                assert!(
                    !matches!(color, Color::Rgb(..) | Color::Indexed(_)),
                    "{color:?} after {keys:?}"
                );
                colored |= color != Color::Reset;
            }
        }
    }
    assert!(colored, "the terminal's palette is used");
}

#[test]
fn no_color_draws_with_attributes_alone() {
    let mut ui = Ui::new(80, 20);
    ui.model.look.color = false;
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>iabc<esc>v");
    for cell in ui.terminal().backend().buffer().content() {
        assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
    }
}

#[test]
fn at_forty_columns_a_prompt_keeps_every_action_in_the_bar() {
    let mut ui = Ui::new(40, 30);
    let mut events = running("list files");
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>");
    for entry in [
        "1 Allow",
        "2 Deny",
        "p sessions",
        "t tasks",
        "^c stop",
        "? keys",
        "q quit",
    ] {
        assert!(ui.shows(entry), "{entry} missing:\n{}", ui.screen());
    }
    ui.tap_text("? keys");
    assert!(
        ui.shows("Quit bot. The daemon and its"),
        "help wraps its descriptions at phone width:\n{}",
        ui.screen()
    );
}

fn option(id: &str, label: &str) -> RequestOption {
    RequestOption {
        id: id.to_owned(),
        label: label.to_owned(),
        description: None,
    }
}

fn decision(thread: ThreadId) -> Decision {
    Decision {
        request: REQUEST,
        thread,
        project: PROJECT,
        turn: TURN,
        details: match approval() {
            ThreadEvent::RequestOpened { details, .. } => details,
            _ => unreachable!(),
        },
        task: None,
        raised_at: Timestamp(0),
    }
}

#[test]
fn word_motions_keep_to_characters_after_a_wide_space() {
    // No-break, em and ideographic spaces are two and three bytes long.
    for space in ['\u{a0}', '\u{2003}', '\u{3000}'] {
        let mut ui = Ui::new(80, 12);
        ui.keys("<enter>");
        ui.send(Event::Paste(format!("a{space}bc{space}d")));
        ui.keys("<esc>bx");
        let text = |ui: &Ui| ui.model.draft().unwrap().text.clone();
        assert_eq!(text(&ui), format!("a{space}c{space}d"), "b then x");
        ui.keys("0wx");
        assert_eq!(text(&ui), format!("a{space}{space}d"), "w then x");
        ui.keys("$hx");
        assert_eq!(text(&ui), format!("a{space}d"), "$, h then x");
        ui.keys("Ae<esc>bbx");
        assert_eq!(text(&ui), format!("{space}de"), "b twice then x");
    }
}

#[test]
fn right_arrow_in_insert_mode_reaches_the_end_of_the_text() {
    let mut ui = Ui::new(80, 12);
    ui.keys("<enter>ab");
    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    ui.send(key(KeyCode::Left));
    ui.send(key(KeyCode::Left));
    ui.send(key(KeyCode::Right));
    ui.send(key(KeyCode::Right));
    ui.keys("c");
    assert_eq!(ui.model.draft().unwrap().text, "abc");
}

#[test]
fn with_two_open_prompts_only_the_one_the_keys_answer_has_numbers() {
    let mut ui = Ui::new(100, 40);
    ui.with_session(&running("x"));
    ui.keys("<down><enter>");
    let mut events = running("x");
    events.push(ThreadEvent::RequestOpened {
        turn: TURN,
        request: REQUEST,
        details: RequestDetails::Approval {
            action: ApprovalAction::Command,
            summary: "rm -rf build".to_owned(),
            options: vec![
                option("allow", "Allow"),
                option("suggestion0", "Always allow rm"),
                option("deny", "Deny"),
            ],
        },
    });
    events.push(ThreadEvent::RequestOpened {
        turn: TURN,
        request: SECOND,
        details: RequestDetails::Approval {
            action: ApprovalAction::Command,
            summary: "curl example.com".to_owned(),
            options: vec![option("allow", "Allow"), option("deny", "Deny")],
        },
    });
    ui.set_thread(&events, Vec::new());
    let screen = ui.screen();
    assert_eq!(screen.matches("Press a number").count(), 1, "{screen}");
    assert!(ui.shows("curl example.com"), "{screen}");
    assert!(ui.shows("Waiting for the request above."), "{screen}");
    assert!(
        !ui.shows("2 Deny"),
        "the second prompt has no numbers:\n{screen}"
    );
    let (_, hint) = ui.find("Press a number").unwrap();
    let (_, second) = ui.find("curl example.com").unwrap();
    assert!(
        hint < second,
        "the hint is under the first prompt:\n{screen}"
    );

    ui.keys("3");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Answer {
                request: REQUEST,
                answer: RequestAnswer::Choose {
                    option: "deny".to_owned(),
                },
            },
        }]
    );
}

#[test]
fn a_number_key_answers_only_a_prompt_already_on_screen() {
    let mut ui = Ui::new(100, 30);
    ui.with_session(&running("x"));
    ui.keys("<down><enter>");
    let mut events = running("x");
    events.push(approval());
    ui.replace_thread(&events, Vec::new());
    ui.keys("1");
    assert_eq!(ui.effects, [], "the prompt was not drawn when 1 was read");
    ui.send(Event::Changed);
    ui.keys("1");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Answer {
                request: REQUEST,
                answer: RequestAnswer::Choose {
                    option: "allow".to_owned(),
                },
            },
        }]
    );
}

#[test]
fn at_forty_columns_a_tap_on_a_decision_opens_its_session() {
    let mut ui = Ui::new(40, 20);
    ui.with_session(&running("say hi"));
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    let mut other = shell.threads[0].clone();
    other.id = OTHER;
    other.title = "second".to_owned();
    shell.threads.push(other);
    shell.decisions.push(decision(THREAD));
    shell.decisions.push(decision(OTHER));
    ui.keys("<esc>t");
    ui.tap_text("! second");
    assert_eq!(ui.model.screen, Screen::Thread(OTHER), "{}", ui.screen());
    ui.keys("t");
    ui.tap_text("! say hi");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD), "{}", ui.screen());
}

#[test]
fn a_message_that_fails_to_send_stays_in_the_composer() {
    let mut ui = Ui::new(100, 24);
    let mut events = running("say hi");
    events.extend(reply("hello there"));
    ui.with_session(&events);
    ui.keys("<down><enter>ithanks<enter>");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Message("thanks".to_owned()),
        }]
    );
    ui.send(Event::Unsent {
        thread: THREAD,
        text: "thanks".to_owned(),
        reason: "sending the message: not connected".to_owned(),
    });
    assert_eq!(ui.model.draft().unwrap().text, "thanks");
    assert!(ui.shows("› thanks"), "{}", ui.screen());
    assert!(ui.shows("not connected"), "{}", ui.screen());
}

#[test]
fn a_composer_squeezed_to_one_row_still_draws() {
    for height in 0..12 {
        for width in [0, 1, 5, 40, 80] {
            let mut ui = Ui::new(width, height);
            ui.keys("<enter>hello");
            let _ = ui.screen();
            ui.keys("<esc>");
            let _ = ui.screen();
        }
    }
}

/// A new session's composer holding `text` in normal mode, the cursor on
/// its first character, after `keys`.
fn edited(text: &str, keys: &str) -> (String, usize) {
    let mut ui = Ui::new(80, 20);
    ui.keys("<enter>");
    ui.send(Event::Paste(text.to_owned()));
    ui.keys("<esc>gg0");
    ui.keys(keys);
    let draft = ui.model.draft().unwrap();
    (draft.text.clone(), draft.cursor)
}

#[test]
fn the_composer_speaks_vim() {
    let text = |keys| edited("one two three\nfour five\nsix", keys).0;
    assert_eq!(text("dd"), "four five\nsix");
    assert_eq!(text("2dd"), "six");
    assert_eq!(text("jdd"), "one two three\nsix");
    assert_eq!(text("dw"), "two three\nfour five\nsix");
    assert_eq!(text("2dw"), "three\nfour five\nsix");
    assert_eq!(
        text("wwdw"),
        "one two \nfour five\nsix",
        "dw stops at the line's end"
    );
    assert_eq!(text("cwuno<esc>"), "uno two three\nfour five\nsix");
    assert_eq!(text("wciwdos<esc>"), "one dos three\nfour five\nsix");
    assert_eq!(text("daw"), "two three\nfour five\nsix");
    assert_eq!(text("D"), "\nfour five\nsix");
    assert_eq!(text("wC2<esc>"), "one 2\nfour five\nsix");
    assert_eq!(text("x"), "ne two three\nfour five\nsix");
    assert_eq!(text("3x"), " two three\nfour five\nsix");
    assert_eq!(text("$X"), "one two thre\nfour five\nsix");
    assert_eq!(text("fwx"), "one to three\nfour five\nsix");
    assert_eq!(text("dtt"), "two three\nfour five\nsix");
    assert_eq!(text("J"), "one two three four five\nsix");
    assert_eq!(text("~~"), "ONe two three\nfour five\nsix");
    assert_eq!(text("rX"), "Xne two three\nfour five\nsix");
    assert_eq!(text("Szero<esc>"), "zero\nfour five\nsix");
    assert_eq!(text("ccnew<esc>"), "new\nfour five\nsix");
    assert_eq!(text("onext<esc>"), "one two three\nnext\nfour five\nsix");
    assert_eq!(text("Oprev<esc>"), "prev\none two three\nfour five\nsix");
    assert_eq!(text("yyjp"), "one two three\nfour five\none two three\nsix");
    assert_eq!(text("ywP"), "one one two three\nfour five\nsix");
    assert_eq!(text("ddGp"), "four five\nsix\none two three");
    assert_eq!(text("G$a!<esc>"), "one two three\nfour five\nsix!");
    assert_eq!(text("ddu"), "one two three\nfour five\nsix");
    assert_eq!(text("ddu<c-r>"), "four five\nsix");
    assert_eq!(
        text("Afoo<esc>u"),
        "one two three\nfour five\nsix",
        "an insert is one change"
    );
}

#[test]
fn visual_mode_selects_then_acts() {
    let text = |keys| edited("one two three\nfour five\nsix", keys).0;
    assert_eq!(text("vwd"), "wo three\nfour five\nsix");
    assert_eq!(text("veyP"), "oneone two three\nfour five\nsix");
    assert_eq!(text("Vjd"), "six");
    assert_eq!(text("wviwcX<esc>"), "one X three\nfour five\nsix");
    assert_eq!(text("v$~"), "ONE TWO THREE\nfour five\nsix");
    assert_eq!(
        text("lvlo<esc>"),
        "one two three\nfour five\nsix",
        "o and esc change nothing"
    );
    assert_eq!(text("VjJ"), "one two three four five\nsix");
}

#[test]
fn text_objects_reach_brackets_and_quotes() {
    let text = |keys| edited("say(\"hi there\", (1, 2))", keys).0;
    assert_eq!(text("fhdi\""), "say(\"\", (1, 2))");
    assert_eq!(text("fhda\""), "say(, (1, 2))");
    assert_eq!(text("f1di("), "say(\"hi there\", ())");
    assert_eq!(text("fhdib"), "say()");
    assert_eq!(text("f1va(d"), "say(\"hi there\", )");
}

#[test]
fn shift_enter_and_alt_enter_start_a_new_line() {
    let mut ui = Ui::new(80, 20);
    ui.keys("<enter>one<s-enter>two<a-enter>three<c-j>four");
    assert_eq!(ui.model.draft().unwrap().text, "one\ntwo\nthree\nfour");
    assert!(ui.effects.is_empty(), "nothing was sent");
    ui.keys("<enter>");
    assert!(
        matches!(&ui.effects[..], [Effect::Start { prompt, .. }] if prompt == "one\ntwo\nthree\nfour")
    );
}

#[test]
fn the_pane_prefix_moves_focus_by_direction() {
    use botd_tui::{Focus, Mode};
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>");
    assert_eq!(ui.model.focus, Focus::Transcript);
    ui.keys("<c-x>");
    assert!(
        ui.shows("^X PANES"),
        "the armed prefix shows:\n{}",
        ui.screen()
    );
    assert!(
        ui.shows("Focus Tasks") && ui.shows("This pane"),
        "the menu lists the pane keys:\n{}",
        ui.screen()
    );
    ui.keys("l");
    assert_eq!(ui.model.focus, Focus::Side);
    assert!(!ui.shows("^X PANES"), "the prefix is one key long");
    ui.keys("<c-x>h");
    assert_eq!(ui.model.focus, Focus::Transcript);
    ui.keys("<c-x>j");
    assert_eq!(ui.model.focus, Focus::Composer(Mode::Insert));
    ui.keys("hi<c-x>k");
    assert_eq!(ui.model.focus, Focus::Transcript);
    assert_eq!(ui.model.draft().unwrap().text, "hi", "the draft stays");
    ui.keys("<c-x>z");
    assert!(!ui.model.panes, "a key the prefix does not bind leaves it");
    assert_eq!(ui.model.focus, Focus::Transcript);
    ui.keys("<c-x>p");
    assert!(ui.shows("Sessions"), "{}", ui.screen());
    ui.keys("<esc><c-x>q");
    assert!(ui.model.quit);
}

#[test]
fn at_forty_columns_the_pane_prefix_opens_the_task_pane() {
    use botd_tui::Focus;
    let mut ui = Ui::new(40, 30);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter><c-x>l");
    assert_eq!(ui.model.focus, Focus::Side);
    assert!(ui.shows("conversation"), "{}", ui.screen());
    ui.keys("<c-x>h");
    assert_eq!(ui.model.focus, Focus::Transcript);
    assert!(!ui.shows("conversation"), "{}", ui.screen());
}

#[test]
fn the_focused_pane_is_drawn_in_the_accent_color() {
    let mut ui = Ui::new(100, 20);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>");
    let corner = |ui: &Ui, x: u16, y: u16| ui.terminal().backend().buffer()[(x, y)].fg;
    assert_eq!(corner(&ui, 0, 0), Color::Cyan, "the conversation has focus");
    let prompt_row = ui.find("press i to write").unwrap().1;
    assert_ne!(corner(&ui, 1, prompt_row), Color::Cyan);
    ui.keys("i");
    assert_eq!(corner(&ui, 0, 0), Color::DarkGray);
    assert_eq!(
        corner(&ui, 1, prompt_row),
        Color::Cyan,
        "the composer has focus"
    );
    assert!(ui.shows("INSERT"));
}

#[test]
fn review_findings_behave_as_vim() {
    let text = |t: &str, keys| edited(t, keys).0;
    let cursor = |t: &str, keys| edited(t, keys).1;
    // ~ on a letter whose other case is shorter keeps the cursor on a character.
    assert_eq!(text("\u{2126}é", "~"), "ωé");
    assert_eq!(cursor("\u{212A}éé", "~"), 1);
    // cw on a word's last character changes only that character.
    assert_eq!(text("foo bar", "llcwX<esc>"), "foX bar");
    assert_eq!(text("a b c", "cwX<esc>"), "X b c");
    // d$ and y$ on an empty line take nothing.
    assert_eq!(text("a\n\nb", "jd$"), "a\n\nb");
    assert_eq!(text("a\n\nb", "jy$P"), "a\n\nb");
    // j and k remember the column, and $ sticks to line ends.
    assert_eq!(cursor("hello\nhi\nworld", "4ljj"), 13);
    assert_eq!(cursor("hello\nhi\nworld wide", "$jj"), 18);
    // 1G is the first line.
    assert_eq!(cursor("a\nb\nc", "G1G"), 0);
    // A count of lines past the end takes the lines that are there.
    assert_eq!(text("a\nb\nc", "j5dd"), "a");
    // J after trailing space adds no second space.
    assert_eq!(text("a \nb", "J"), "a b");
}

#[test]
fn the_pane_prefix_works_after_a_half_typed_command() {
    let mut ui = Ui::new(80, 20);
    ui.keys("<enter>abc<esc>g<c-x>");
    assert!(ui.model.panes);
}

#[test]
fn a_selection_survives_a_message_put_back() {
    let mut ui = Ui::new(80, 20);
    ui.with_session(&running("list files"));
    ui.keys("<down><enter>iabc<esc>0lv");
    ui.send(Event::Unsent {
        thread: THREAD,
        text: "é".to_owned(),
        reason: "offline".to_owned(),
    });
    ui.keys("y");
    assert_eq!(ui.model.register.text, "b");
}

/// A session at work: two subagents, one done and one running, and a
/// command in flight.
fn with_agents(ui: &mut Ui) {
    let tool = |n: u128, name: &str, description: &str, done: bool| ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(n),
        content: HarnessContent::Tool {
            name: name.to_owned(),
            input: serde_json::json!({
                "description": description,
                "subagent_type": "Explore",
                "prompt": format!("Find out: {description}"),
            }),
        },
        outcome: done.then(|| ItemOutcome {
            status: ClosedStatus::Completed,
            result: Some(botd_client::domain::ItemResult::Tool {
                output: serde_json::json!("The login form posts to /session."),
                is_error: false,
            }),
        }),
    };
    let mut events = running("fix the login page");
    events.push(tool(3, "Task", "Map the auth code", true));
    events.push(tool(4, "Agent", "Review the form", false));
    events.push(ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(5),
        content: HarnessContent::Command {
            command: "cargo test -p web".to_owned(),
        },
        outcome: None,
    });
    ui.with_session(&events);
}

#[test]
fn the_task_pane_lists_a_task_with_its_thread_tree() {
    let mut ui = Ui::new(110, 24);
    with_agents(&mut ui);
    ui.keys("<down><enter>");
    assert!(ui.shows("⠋ say hi"), "{}", ui.screen());
    assert!(ui.shows("$ cargo test -p web"), "{}", ui.screen());
    assert!(ui.shows("⠋ conversation"), "{}", ui.screen());
    assert!(ui.shows("├ ✓ Map the auth code"), "{}", ui.screen());
    assert!(ui.shows("└ ⠋ Review the form"), "{}", ui.screen());
    ui.send(Event::Tick);
    assert!(ui.shows("⠙ say hi"), "the spinner turns: {}", ui.screen());
    assert!(ui.shows("✓ Map the auth code"), "done stays still");
}

#[test]
fn a_task_folds_and_opens_its_menu_details_and_threads() {
    use botd_tui::{Focus, Overlay};
    let mut ui = Ui::new(110, 24);
    with_agents(&mut ui);
    ui.keys("<down><enter><c-x>lj");
    assert_eq!(ui.model.focus, Focus::Side);
    assert!(ui.shows("2 of 2") || ui.shows("1 of 1"), "{}", ui.screen());
    ui.keys("h");
    assert!(ui.shows("▸ 3 threads"), "{}", ui.screen());
    assert!(!ui.shows("├ ✓ Map the auth code"), "{}", ui.screen());
    ui.keys("l");
    assert!(ui.shows("├ ✓ Map the auth code"), "{}", ui.screen());

    ui.keys("<enter>");
    assert!(
        matches!(ui.model.overlay, Some(Overlay::Task { .. })),
        "{}",
        ui.screen()
    );
    assert!(ui.shows("d Details"), "{}", ui.screen());
    assert!(ui.shows("c Chat"), "{}", ui.screen());
    ui.keys("jjj<enter>");
    assert!(ui.shows("Find out: Map the auth code"), "{}", ui.screen());
    assert!(
        ui.shows("The login form posts to /session."),
        "{}",
        ui.screen()
    );
    ui.keys("<esc>d");
    assert!(ui.shows("Changed files"), "{}", ui.screen());
    assert!(ui.shows("Threads"), "{}", ui.screen());
    ui.keys("c");
    assert_eq!(ui.model.overlay, None);
    assert_eq!(ui.model.focus, Focus::Composer(botd_tui::Mode::Insert));
}

#[test]
fn a_tap_on_a_thread_in_the_tree_opens_it() {
    let mut ui = Ui::new(110, 24);
    with_agents(&mut ui);
    ui.keys("<down><enter>");
    ui.tap_text("└ ⠋ Review the form");
    assert!(ui.shows("Find out: Review the form"), "{}", ui.screen());
    ui.keys("<esc>");
    ui.tap_text("say hi");
    assert!(
        ui.shows("d Details"),
        "a tap on a task opens its menu: {}",
        ui.screen()
    );
}

#[test]
fn the_options_bar_draws_keys_without_a_background() {
    use ratatui::style::Modifier;
    let mut ui = Ui::new(100, 24);
    ui.with_session(&running("say hi"));
    ui.keys("<down><enter>");
    let buffer = ui.terminal().backend().buffer().clone();
    let bar = buffer.area.height - 1;
    for x in 0..buffer.area.width {
        let cell = &buffer[(x, bar)];
        assert!(
            !cell.modifier.contains(Modifier::REVERSED),
            "reversed key at {x}"
        );
        assert_eq!(cell.bg, Color::Reset, "a background at {x}");
    }
}

#[test]
fn review_findings_on_the_task_pane() {
    use botd_tui::{Overlay, Target};
    // A compact tap lands on the row drawn, focused or not.
    let mut ui = Ui::new(110, 10);
    with_agents(&mut ui);
    ui.keys("<down><enter>");
    ui.tap_text("Map the auth code");
    assert!(
        matches!(ui.model.overlay, Some(Overlay::Details { target: Target::Agent { item, .. }, .. }) if item == ItemId::from_u128(3)),
        "{}",
        ui.screen()
    );

    // A tap on the pane's edge opens nothing hidden below it.
    let mut ui = Ui::new(110, 6);
    with_agents(&mut ui);
    ui.keys("<down><enter>");
    ui.tap(76, 4);
    assert_eq!(ui.model.overlay, None, "{}", ui.screen());

    // A decision arriving leaves the selection on its task.
    let mut ui = Ui::new(110, 24);
    with_agents(&mut ui);
    ui.keys("<down><enter><c-x>l");
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.decisions.push(decision(THREAD));
    ui.send(Event::Changed);
    ui.keys("d");
    assert!(
        matches!(ui.model.overlay, Some(Overlay::Details { .. })),
        "{}",
        ui.screen()
    );
}

#[test]
fn the_command_palette_finds_and_runs_any_command() {
    let mut ui = Ui::new(100, 30);
    ui.with_session(&running("say hi"));
    ui.keys("<down><enter><c-x>P");
    assert!(ui.shows("Commands"), "{}", ui.screen());
    assert!(ui.shows("Show or hide the task pane."), "{}", ui.screen());
    assert!(ui.shows("Interrupt the running turn."), "{}", ui.screen());
    ui.keys("keys");
    assert!(
        !ui.shows("Interrupt the running turn."),
        "the query filters: {}",
        ui.screen()
    );
    ui.keys("<enter>");
    assert!(ui.shows("Keys"), "running a command: {}", ui.screen());

    // p switches; P lists commands.
    ui.keys("<esc><c-x>p");
    assert!(ui.shows("Sessions"), "{}", ui.screen());
    ui.keys("<esc><c-x>P");
    ui.keys("stop<enter>");
    assert!(
        ui.effects.iter().any(|e| matches!(
            e,
            Effect::Send {
                command: Command::Interrupt(_),
                ..
            }
        )),
        "a palette command's effects run: {:?}",
        ui.effects
    );
}

#[test]
fn the_conversation_shows_the_threads_its_agent_started_as_a_tree() {
    let mut ui = Ui::new(110, 24);
    with_agents(&mut ui);
    ui.keys("<down><enter>");
    assert!(ui.shows("⑂ started 2 threads"), "{}", ui.screen());
    assert!(
        ui.shows("├ ● Map the auth code  Explore"),
        "{}",
        ui.screen()
    );
    assert!(
        ui.shows("│   ⎿ The login form posts to /session."),
        "{}",
        ui.screen()
    );
    assert!(ui.shows("└ … Review the form  Explore"), "{}", ui.screen());
}

#[test]
fn contacts_never_use_management_inventory() {
    for width in [38, 120] {
        let mut ui = Ui::new(width, 24);
        with_bot_tasks(&mut ui);
        ui.keys("<c-b>");
        assert!(ui.shows("Contacts") && ui.shows("refreshing"));
        assert!(!ui.shows("chief"));
        ui.shell.sync = SyncState::Stale;
        ui.send(Event::Changed);
        assert!(ui.shows("offline"));
        ui.shell.sync = SyncState::Failed("private diagnostic".into());
        ui.send(Event::Changed);
        assert!(ui.shows("no access") && !ui.shows("private diagnostic"));
        ui.keys("<c-b>");
        assert!(ui.shows("Sessions"));
    }
}

#[test]
fn disconnected_hosts_cannot_open_the_active_thread() {
    let mut ui = Ui::new(40, 24);
    with_bot_tasks(&mut ui);
    ui.model.host_name = Some("studio".into());
    ui.model.known_hosts = vec!["studio".into(), "nas".into()];
    ui.tap_text("contacts");
    assert!(ui.shows("not connected · nas"), "{}", ui.screen());
    ui.tap_text("nas");
    assert_eq!(ui.model.thread(), None);
}

#[test]
fn observer_cannot_submit_a_draft() {
    let mut ui = Ui::new(55, 24);
    with_bot_tasks(&mut ui);
    ui.tap_text("chief");
    if let Status::Connected { role, .. } = &mut ui.status {
        *role = Role::Observer;
    }
    ui.keys("ihello<enter>");
    assert_eq!(ui.effects, Vec::<Effect>::new());
    assert!(ui.shows("read only"));
    assert_eq!(ui.model.draft().unwrap().text, "hello");
}

/// A bot, chief, whose standing thread is the session's thread, with a
/// task that has two workers, one started by the other, a subtask with a
/// worker of its own, and a finished task.
fn with_bot_tasks(ui: &mut Ui) {
    use botd_client::domain::{BotId, TaskId, TaskPhase};
    use botd_client::protocol::{BotSummary, TaskSummary};
    let bot = BotId::from_u128(70);
    let task =
        |n: u128, title: &str, phase: TaskPhase, doing: Option<&str>, parent: Option<u128>| {
            TaskSummary {
                after: Vec::new(),
                waiting_on: Vec::new(),
                id: TaskId::from_u128(n),
                bot,
                title: title.to_owned(),
                phase,
                doing: doing.map(str::to_owned),
                parent: parent.map(TaskId::from_u128),
                project: Some(PROJECT),
                open_decisions: 0,
                journal_len: 0,
                needs_user: false,
                threads: Vec::new(),
                created_at: Timestamp(0),
                updated_at: Timestamp(i64::try_from(n).unwrap()),
            }
        };
    ui.with_session(&running("plan the week"));
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.threads[0].bot = Some(bot);
    "chief".clone_into(&mut shell.threads[0].title);
    shell.bots = vec![BotSummary {
        id: bot,
        name: "chief".to_owned(),
        description: String::new(),
        standing_thread: Some(THREAD),
    }];
    let worker = |n: u128, title: &str, task: u128, parent: ThreadId| {
        let mut t = shell_thread(title);
        t.id = ThreadId::from_u128(n);
        t.bot = Some(bot);
        t.task = Some(TaskId::from_u128(task));
        t.parent = Some(parent);
        t
    };
    let w1 = worker(81, "Read the login code", 90, THREAD);
    let w2 = worker(82, "Write the fix", 90, ThreadId::from_u128(81));
    let w3 = worker(83, "Draft the release note", 91, THREAD);
    shell.threads.extend([w1, w2, w3]);
    let mut fix = task(
        90,
        "Fix the login page",
        TaskPhase::Working,
        Some("running the tests"),
        None,
    );
    fix.threads = vec![ThreadId::from_u128(81), ThreadId::from_u128(82)];
    let mut note = task(91, "Release note", TaskPhase::Working, None, Some(90));
    note.threads = vec![ThreadId::from_u128(83)];
    shell.tasks = vec![
        fix,
        note,
        task(92, "Tidy the docs", TaskPhase::Done, None, None),
    ];
    ui.send(Event::Changed);
}

fn shell_thread(title: &str) -> ThreadSummary {
    ThreadSummary {
        id: THREAD,
        project: PROJECT,
        title: title.to_owned(),
        profile: profile(),
        model: model_selection(),
        permission_mode: PermissionMode::ApprovalRequired,
        tools: botd_client::domain::Tools::all(),
        origin: botd_client::domain::ThreadOrigin::Session,
        bot: None,
        task: None,
        parent: None,
        status: ThreadStatus::Running,
        archived: false,
        turns: 1,
        queued_turns: 0,
        open_decisions: 0,
        created_at: Timestamp(0),
        last_activity_at: Timestamp(0),
    }
}

#[test]
fn a_bot_shows_its_tasks_with_their_workers_and_subtasks() {
    let mut ui = Ui::new(120, 30);
    with_bot_tasks(&mut ui);
    ui.keys("<down><enter>");
    let screen = ui.screen();
    assert!(screen.contains("⠋ Fix the login page"), "{screen}");
    assert!(screen.contains("running the tests"), "{screen}");
    assert!(screen.contains("⠋ Read the login code"), "{screen}");
    assert!(
        screen.contains("└ ⠋ Write the fix"),
        "a worker under the one that started it: {screen}"
    );
    assert!(screen.contains("⠋ subtask: Release note"), "{screen}");
    assert!(screen.contains("└ ⠋ Draft the release"), "{screen}");
    assert!(
        screen.contains("✓ Tidy the docs"),
        "a finished task stays below: {screen}"
    );
}

#[test]
fn a_bot_task_opens_its_menu_threads_and_subtasks() {
    use botd_tui::{CardId, Overlay};
    let mut ui = Ui::new(120, 30);
    with_bot_tasks(&mut ui);
    ui.keys("<down><enter><c-x>l<enter>");
    assert!(ui.shows("d Details"), "{}", ui.screen());
    ui.keys("d");
    assert!(ui.shows("bot     chief"), "{}", ui.screen());
    assert!(ui.shows("doing   running the tests"), "{}", ui.screen());
    ui.keys("<esc><enter>");
    // Details, Chat, then the first worker.
    ui.keys("jj<enter>");
    assert_eq!(ui.model.screen, Screen::Thread(ThreadId::from_u128(81)));
    ui.tap_text("subtask: Release note");
    assert!(
        matches!(
            ui.model.overlay,
            Some(Overlay::Task {
                card: CardId::Task(_),
                ..
            })
        ),
        "{}",
        ui.screen()
    );
    ui.keys("c");
    assert_eq!(
        ui.model.screen,
        Screen::Thread(ThreadId::from_u128(83)),
        "a subtask's chat is its worker"
    );
}

#[test]
fn the_chat_shows_the_workers_tasks_and_threads_a_bot_reached() {
    let mut ui = Ui::new(110, 24);
    let call = |n: u128, name: &str, input: serde_json::Value| ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(n),
        content: HarnessContent::Tool {
            name: name.to_owned(),
            input,
        },
        outcome: Some(ItemOutcome {
            status: ClosedStatus::Completed,
            result: Some(botd_client::domain::ItemResult::Tool {
                output: serde_json::json!("{\"thread\":\"x\"}"),
                is_error: false,
            }),
        }),
    };
    let mut events = running("plan the week");
    events.push(call(
        3,
        "mcp__botd__start_worker",
        serde_json::json!({"title": "Read the login code", "prompt": "Read it"}),
    ));
    events.push(call(
        4,
        "mcp__botd__create_subtask",
        serde_json::json!({"parent": "p", "title": "Release note", "brief": "b"}),
    ));
    events.push(call(
        5,
        "mcp__botd__message_thread",
        serde_json::json!({"thread": "t", "text": "Also check the logout page"}),
    ));
    ui.with_session(&events);
    ui.keys("<down><enter>");
    let screen = ui.screen();
    assert!(screen.contains("⑂ reached 3 threads and tasks"), "{screen}");
    assert!(
        screen.contains("├ ● started Read the login code"),
        "{screen}"
    );
    assert!(screen.contains("├ ● filed Release note"), "{screen}");
    assert!(
        screen.contains("└ ● messaged Also check the logout page"),
        "{screen}"
    );
    assert!(
        !screen.contains("{\"thread\""),
        "a tool's own answer stays out: {screen}"
    );
}

fn raised(n: u128, thread: ThreadId, kind: DecisionKind, question: &str, at: i64) -> AgentDecision {
    let options = if kind == DecisionKind::Question {
        vec!["ship it".to_owned(), "wait".to_owned()]
    } else {
        Vec::new()
    };
    AgentDecision {
        decision: DecisionId::from_u128(n),
        thread,
        project: PROJECT,
        task: None,
        kind,
        question: question.to_owned(),
        options,
        raised_at: Timestamp(at),
    }
}

#[test]
fn the_queue_holds_agent_questions_and_attention_items_oldest_first() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("say hi"));
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    let mut request = decision(THREAD);
    request.raised_at = Timestamp(2_000);
    shell.decisions.push(request);
    shell.agent_decisions.push(raised(
        1,
        THREAD,
        DecisionKind::Attention {
            cause: Attention::MemoryUnreachable,
        },
        "",
        3_000,
    ));
    shell.agent_decisions.push(raised(
        2,
        THREAD,
        DecisionKind::Question,
        "Ship the release?",
        1_000,
    ));
    let screen = ui.screen();
    let at = |text: &str| {
        screen
            .find(text)
            .unwrap_or_else(|| panic!("{text}:\n{screen}"))
    };
    assert!(at("? Ship the release?") < at("! say hi"), "{screen}");
    assert!(at("! say hi") < at("! memory unreachable"), "{screen}");
}

#[test]
fn an_agent_question_is_answered_from_the_composer_by_option_or_words() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("say hi"));
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.agent_decisions.push(raised(
        2,
        THREAD,
        DecisionKind::Question,
        "Ship the release?",
        1_000,
    ));
    // Enter on the question opens its thread with the composer answering.
    ui.keys("<down><enter><c-x>l<enter>");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    assert!(
        ui.shows("? Ship the release?  1 ship it · 2 wait"),
        "{}",
        ui.screen()
    );
    ui.keys("2<enter>");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Decide {
                decision: DecisionId::from_u128(2),
                answer: DecisionAnswer::Choose {
                    option: "wait".to_owned()
                },
            },
        }]
    );
    // One answer only: the next message is a message.
    ui.keys("again<enter>");
    assert_eq!(
        ui.effects[1],
        Effect::Send {
            thread: THREAD,
            command: Command::Message("again".to_owned()),
        }
    );
    // Words of the person's own are an answer too.
    ui.keys("<esc><c-x>l<enter>after the tests<enter>");
    assert_eq!(
        ui.effects[2],
        Effect::Send {
            thread: THREAD,
            command: Command::Decide {
                decision: DecisionId::from_u128(2),
                answer: DecisionAnswer::Text {
                    text: "after the tests".to_owned()
                },
            },
        }
    );
}

#[test]
fn a_tool_opens_in_the_threads_folder_only_where_it_can_run() {
    use botd_tui::{Folder, Launch, Tools};
    let mut ui = Ui::new(120, 30);
    let mut events = running("say hi");
    events.push(ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(3),
        content: HarnessContent::FileChange {
            files: vec![botd_client::domain::FileChange {
                path: format!("{HOME}/notes/plan's.md"),
                change: botd_client::domain::FileChangeKind::Modify,
            }],
        },
        outcome: None,
    });
    ui.with_session(&events);
    ui.keys("<down><enter>");
    ui.keys("<c-x>");
    assert!(!ui.shows("git"), "no tool is set: {}", ui.screen());
    ui.keys("<esc>");

    ui.model.tools = Tools {
        diff: Some("git diff {base} | ydiff -s".to_owned()),
        git: Some("lazygit".to_owned()),
        markdown: Some("leaf --watch {file}".to_owned()),
        files: None,
        browser: None,
    };
    let root = ui.shell.mirror.as_ref().unwrap().shell.projects[0]
        .root
        .clone();
    ui.model.folders.insert(root.clone(), Folder::Plain);
    ui.keys("<c-x>");
    assert!(ui.shows("diff"), "{}", ui.screen());
    assert!(!ui.shows("git "), "git needs a repository: {}", ui.screen());
    assert!(ui.shows("markdown"), "{}", ui.screen());
    ui.keys("<esc>");

    ui.model.folders.insert(root.clone(), Folder::Git);
    ui.keys("<c-x>g");
    assert_eq!(
        ui.effects,
        [Effect::Tool(Launch {
            command: "lazygit".to_owned(),
            folder: root.clone(),
        })]
    );
    ui.keys("<c-x>d");
    assert_eq!(
        ui.effects[1],
        Effect::Tool(Launch {
            command: "git diff HEAD | ydiff -s".to_owned(),
            folder: root.clone(),
        })
    );
    ui.keys("<c-x>Prepository");
    assert!(
        ui.shows("tools.git"),
        "the palette finds it: {}",
        ui.screen()
    );
    ui.keys("<esc>");

    // A tool that takes {file} asks for one: a changed file or a typed path.
    ui.keys("<c-x>m");
    assert!(ui.shows(" Files "), "{}", ui.screen());
    assert!(ui.shows("notes/plan's.md"), "{}", ui.screen());
    ui.keys("<enter>");
    assert_eq!(
        ui.effects[2],
        Effect::Tool(Launch {
            command: r"leaf --watch 'notes/plan'\''s.md'".to_owned(),
            folder: root.clone(),
        })
    );
    ui.keys("<c-x>mREADME.md<enter>");
    assert_eq!(
        ui.effects[3],
        Effect::Tool(Launch {
            command: "leaf --watch 'README.md'".to_owned(),
            folder: root.clone(),
        })
    );

    // A folder that is not on this machine has no tools.
    ui.model.folders.insert(root, Folder::Absent);
    ui.keys("<c-x>g<c-x>m");
    assert_eq!(ui.effects.len(), 4, "{:?}", ui.effects);
    assert_eq!(ui.model.overlay, None);
}

#[test]
fn the_browser_opens_a_link_from_the_thread_even_when_its_folder_is_elsewhere() {
    use botd_tui::{Folder, Launch, Tools};
    let mut ui = Ui::new(120, 30);
    let mut events = running("say hi");
    events.push(ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(3),
        content: HarnessContent::AssistantMessage {
            text: "The fix is in [the PR](https://github.com/o/r/pull/9). See https://botd.sh/x."
                .to_owned(),
        },
        outcome: None,
    });
    ui.with_session(&events);
    ui.keys("<down><enter>");
    ui.model.tools = Tools {
        browser: Some("carbonyl {url}".to_owned()),
        ..Tools::default()
    };
    let root = ui.shell.mirror.as_ref().unwrap().shell.projects[0]
        .root
        .clone();
    ui.model.folders.insert(root, Folder::Absent);
    ui.keys("<c-x>b");
    assert!(ui.shows(" Links "), "{}", ui.screen());
    assert!(ui.shows("https://github.com/o/r/pull/9"), "{}", ui.screen());
    ui.keys("<down><enter>");
    assert_eq!(
        ui.effects,
        [Effect::Tool(Launch {
            command: "carbonyl 'https://botd.sh/x'".to_owned(),
            folder: ui.model.home.clone(),
        })]
    );
}

#[test]
fn under_rex_the_picker_opens_a_session_in_a_new_tab() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("say hi"));
    ui.model.host = Host::Rex;
    ui.keys("<down>");
    assert!(ui.shows("new tab"), "{}", ui.screen());
    ui.keys("<c-t>");
    assert_eq!(
        ui.effects,
        [Effect::NewTab(vec![
            "botui".to_owned(),
            "attach".to_owned(),
            "--session".to_owned(),
            THREAD.to_string(),
        ])]
    );
    assert_eq!(ui.model.overlay, None);
    assert_eq!(ui.model.screen, Screen::Empty, "this tab stays as it was");

    // Without Rex the same key opens it here.
    ui.model.host = Host::Plain;
    ui.keys("p");
    assert!(!ui.shows("new tab"), "{}", ui.screen());
    ui.keys("<down><c-t>");
    assert_eq!(ui.effects.len(), 1);
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
}

#[test]
fn rex_pane_actions_only_target_existing_threads_and_leave_the_source_alone() {
    for (key, label, direction) in [
        ("<c-r>", "split right", botd_tui::Split::Right),
        ("<c-o>", "split below", botd_tui::Split::Below),
    ] {
        let mut ui = Ui::new(120, 30);
        with_bot_tasks(&mut ui);
        ui.model.host = Host::Rex;
        ui.model.host_name = Some("nas".into());
        ui.keys(key);
        assert!(ui.effects.is_empty(), "a new session is not a thread");
        ui.keys("read the login");
        assert!(ui.shows(label), "{}", ui.screen());
        ui.keys(key);
        assert_eq!(
            ui.effects,
            [Effect::Split {
                direction,
                argv: vec![
                    "botui".into(),
                    "--host=nas".into(),
                    "attach".into(),
                    "--thread".into(),
                    ThreadId::from_u128(81).to_string()
                ]
            }]
        );
        assert_eq!(ui.model.screen, Screen::Empty);
        assert_eq!(ui.model.overlay, None);
    }
}

#[test]
fn rex_shortcuts_never_launch_a_stale_selection_or_an_unrelated_picker_action() {
    for key in ["<c-r>", "<c-o>", "<c-t>"] {
        let mut ui = Ui::new(100, 28);
        ui.with_session(&running("say hi"));
        ui.model.host = Host::Rex;
        ui.keys("<down>");
        ui.shell.sync = SyncState::Stale;
        ui.keys(key);
        assert_eq!(ui.effects, [] as [Effect; 0]);
        assert_eq!(ui.model.screen, Screen::Empty);
        assert!(!ui.shows("split right"));

        let mut ui = Ui::new(100, 28);
        ui.with_session(&running("say hi"));
        ui.model.host = Host::Rex;
        ui.keys("<down><enter>P");
        assert!(!ui.shows("split right"));
        let palette = ui.model.overlay.clone();
        assert!(palette.is_some());
        ui.keys(key);
        assert_eq!(ui.model.overlay, palette);
        assert_eq!(ui.effects, [] as [Effect; 0]);
    }
}

#[test]
fn ordinary_terminals_open_the_selected_thread_without_launching_rex() {
    for key in ["<c-r>", "<c-o>"] {
        let mut ui = Ui::new(100, 28);
        ui.with_session(&running("say hi"));
        ui.keys("<down>");
        assert!(!ui.shows("split right"));
        ui.keys(key);
        assert_eq!(ui.model.screen, Screen::Thread(THREAD));
        assert_eq!(ui.effects, [] as [Effect; 0]);
    }
}

#[test]
fn a_rex_tab_keeps_the_standing_thread_when_a_bot_is_renamed() {
    let mut ui = Ui::new(120, 30);
    with_bot_tasks(&mut ui);
    ui.model.host = Host::Rex;
    ui.keys("chief<c-t>");
    assert_eq!(
        ui.effects,
        [Effect::NewTab(vec![
            "botui".into(),
            "attach".into(),
            "--thread".into(),
            THREAD.to_string()
        ])]
    );
}

#[test]
fn the_terminal_hears_the_tab_name_status_and_resume_command() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("say hi"));
    ui.keys("<down><enter>");
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.threads[0].status = ThreadStatus::Waiting;
    shell.decisions.push(decision(THREAD));
    let wanted = ui.wanted();
    assert_eq!(wanted.tab.as_deref(), Some("say hi"));
    assert_eq!(
        wanted.resume,
        Some(vec![
            "botui".to_owned(),
            "attach".to_owned(),
            "--session".to_owned(),
            THREAD.to_string(),
        ])
    );
    let title = "c2F5IGhp"; // "say hi"
    assert_eq!(
        wanted.status[0],
        format!("state=blocked:kind=permission:app=botui:title={title}")
    );
    let child = format!(
        "state=blocked:kind=permission:id=decision/{}:app=botui:title={title}:msg=",
        REQUEST.to_string().replace('-', "")
    );
    assert!(wanted.status[1].starts_with(&child), "{}", wanted.status[1]);
    assert_eq!(wanted.status.len(), 2);
}

#[test]
fn a_notification_from_the_server_shows_in_the_options_bar_until_a_key() {
    let mut ui = Ui::new(120, 30);
    ui.with_session(&running("say hi"));
    let notification = serde_json::from_str(
        r#"{"event":"decision","at":1780308001123,"title":"scout needs your answer","bot":"scout"}"#,
    )
    .expect("a notification");
    ui.send(Event::Notified(notification));
    assert!(
        ui.shows("scout: scout needs your answer"),
        "{}",
        ui.screen()
    );
    ui.keys("<esc>");
    assert!(!ui.shows("scout needs your answer"), "{}", ui.screen());
}

/// A task that comes after another says on its card what it waits on, and
/// its details list what it comes after.
#[test]
fn a_task_card_says_what_it_waits_on() {
    use botd_client::domain::{OrderKind, TaskId, TaskLink};
    let mut ui = Ui::new(110, 30);
    with_bot_tasks(&mut ui);
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    let link = TaskLink {
        task: TaskId::from_u128(90),
        kind: OrderKind::FinishAfter,
    };
    let mut stacked = shell.tasks[0].clone();
    stacked.id = TaskId::from_u128(93);
    "Stack the second PR".clone_into(&mut stacked.title);
    stacked.threads = Vec::new();
    stacked.after = vec![link];
    stacked.waiting_on = vec![link];
    shell.tasks.push(stacked);
    ui.send(Event::Changed);
    ui.keys("<down><enter>");
    assert!(ui.shows("waits to finish on Fix"), "{}", ui.screen());
    assert!(ui.shows("running the tests"), "{}", ui.screen());
}

#[test]
fn command_output_folds_and_settles_once_after_replay() {
    use botd_client::domain::{DeltaChannel, ItemResult};
    for width in [40, 120] {
        let mut ui = Ui::new(width, 28);
        let item = ItemId::from_u128(3);
        let mut events = running("Check the example");
        events.push(ThreadEvent::ItemRecorded {
            turn: TURN,
            item,
            content: HarnessContent::Command {
                command: "cargo test".into(),
            },
            outcome: None,
        });
        ui.with_session(&events);
        ui.keys("<down><enter>");
        let live = Streaming {
            turn: TURN,
            item,
            channel: DeltaChannel::CommandOutput,
            text: "building example".into(),
        };
        ui.set_thread(&events, vec![live]);
        assert!(ui.shows("building example"));
        assert!(ui.shows("… $ cargo test"));
        ui.thread.as_mut().unwrap().sync = SyncState::Stale;
        ui.send(Event::Changed);
        ui.set_thread(&events, vec![]);
        assert!(ui.shows("… $ cargo test"));
        assert!(!ui.shows("building example"));

        events.push(ThreadEvent::ItemClosed {
            turn: TURN,
            item,
            outcome: ItemOutcome {
                status: ClosedStatus::Completed,
                result: Some(ItemResult::Command {
                    output: format!("details\n{}\n1 passed", "界".repeat(500)),
                    exit_code: Some(0),
                }),
            },
        });
        events.extend(reply("The example passed."));
        ui.set_thread(&events, vec![]);
        let screen = ui.screen();
        assert_eq!(screen.matches("$ cargo test").count(), 1, "{screen}");
        assert!(screen.contains("● $ cargo test"), "{screen}");
        assert!(screen.contains("1 passed") && screen.contains("The example passed."));
        assert!(!screen.contains("details"));
        ui.keys("<c-o>gg");
        assert!(ui.shows("details"), "{}", ui.screen());
        ui.tap_text("fold");
        assert!(ui.shows("The example passed."), "{}", ui.screen());
        assert!(!ui.shows("details"));
    }
}

#[test]
fn tool_error_survives_a_snapshot_without_its_body() {
    use botd_client::domain::ItemResult;
    let mut ui = Ui::new(40, 24);
    let item = ItemId::from_u128(3);
    let events = |output| {
        let mut events = running("Check the notes");
        events.push(ThreadEvent::ItemRecorded {
            turn: TURN,
            item,
            content: HarnessContent::Tool {
                name: "Read".into(),
                input: serde_json::json!({"path":"notes.md","extra":"hidden"}),
            },
            outcome: Some(ItemOutcome {
                status: ClosedStatus::Failed,
                result: Some(ItemResult::Tool {
                    output,
                    is_error: true,
                }),
            }),
        });
        events
    };
    ui.with_session(&events(serde_json::json!([{"text":"missing file"}])));
    ui.keys("<down><enter>");
    assert!(ui.shows("✗ Read notes.md"));
    assert!(ui.shows("error") && ui.shows("missing file"));
    assert!(!ui.shows("hidden"));
    ui.replace_thread(&events(serde_json::Value::Null), vec![]);
    ui.thread
        .as_mut()
        .unwrap()
        .mirror
        .as_mut()
        .unwrap()
        .elided
        .insert(item);
    ui.send(Event::Changed);
    assert!(ui.shows("output omitted"), "{}", ui.screen());
    assert!(ui.shows("error") && !ui.shows("null"));
}

#[test]
fn folded_tools_keep_the_target_and_the_pending_question_visible() {
    let mut ui = Ui::new(40, 22);
    let mut events = running("Check the notes");
    events.push(ThreadEvent::ItemRecorded {
        turn: TURN,
        item: ItemId::from_u128(3),
        content: HarnessContent::Tool {
            name: "reader".repeat(12),
            input: serde_json::json!({"path":"notes.md"}),
        },
        outcome: Some(ItemOutcome {
            status: ClosedStatus::Completed,
            result: Some(botd_client::domain::ItemResult::Tool {
                output: serde_json::json!("title\nintro\nbody\nfooter"),
                is_error: false,
            }),
        }),
    });
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>");
    assert!(ui.shows("notes.md") && ui.shows("title") && !ui.shows("footer"));
    assert!(ui.shows("Allow this command?"), "{}", ui.screen());
    ui.tap_text("output");
    assert!(ui.shows("footer") && ui.shows("Allow this command?"));
}

fn omitted(width: u16) -> Ui {
    use botd_client::domain::ItemResult;
    let mut ui = Ui::new(width, 22);
    let mut events = running("Check the example");
    for (n, name) in [(3, "alpha.md"), (4, "beta.md")] {
        events.push(ThreadEvent::ItemRecorded {
            turn: TURN,
            item: ItemId::from_u128(n),
            content: HarnessContent::Tool {
                name: "Read".into(),
                input: serde_json::json!({"path":name}),
            },
            outcome: Some(ItemOutcome {
                status: ClosedStatus::Completed,
                result: Some(ItemResult::Tool {
                    output: serde_json::Value::Null,
                    is_error: false,
                }),
            }),
        });
    }
    events.extend(reply("Both checked."));
    ui.with_session(&events);
    ui.shell.mirror.as_mut().unwrap().shell.threads[0].status = ThreadStatus::Idle;
    ui.thread
        .as_mut()
        .unwrap()
        .mirror
        .as_mut()
        .unwrap()
        .elided
        .extend([ItemId::from_u128(3), ItemId::from_u128(4)]);
    ui.keys("<down><enter>");
    ui.effects.clear();
    ui
}

#[test]
fn omitted_output_is_only_fetched_on_request() {
    for width in [40, 120] {
        let mut ui = omitted(width);
        ui.keys("kG<c-o>o[");
        assert_eq!(ui.effects, Vec::<Effect>::new());
        assert!(
            ui.shows("Read alpha.md") && ui.shows("fetch"),
            "{}",
            ui.screen()
        );
        ui.tap_text("fetch");
        assert!(ui.shows("Loading"), "{}", ui.screen());
        ui.keys("<enter>");
        assert_eq!(ui.effects.len(), 1);
    }
}

fn fetch(ui: &mut Ui) -> botd_tui::OutputRequest {
    ui.keys("<enter>");
    let [Effect::FetchOutput(key)] = ui.effects.as_slice() else {
        panic!("{}", ui.screen())
    };
    let key = *key;
    ui.effects.clear();
    key
}

#[test]
fn a_late_answer_cannot_replace_a_different_selection_or_another_attempt() {
    use botd_tui::OutputBody;
    let mut ui = omitted(40);
    ui.keys("o");
    let beta = fetch(&mut ui);
    assert_eq!(beta.item, ItemId::from_u128(4));
    ui.keys("[");
    let alpha = fetch(&mut ui);
    assert_eq!((alpha.thread, alpha.item), (THREAD, ItemId::from_u128(3)));
    ui.send(Event::Output(beta, OutputBody::Text("wrong item".into())));
    assert!(ui.shows("Loading") && !ui.shows("wrong item"));
    ui.keys("<esc>o[");
    let again = fetch(&mut ui);
    ui.send(Event::Output(alpha, OutputBody::Text("old answer".into())));
    assert!(ui.shows("Loading") && !ui.shows("old answer"));
    ui.send(Event::Output(
        again,
        OutputBody::Text("current answer".into()),
    ));
    assert!(ui.shows("current answer"));
    ui.keys("]");
    assert!(!ui.shows("current answer"));
    let pending = fetch(&mut ui);
    ui.model.screen = Screen::Thread(OTHER);
    ui.send(Event::Output(
        pending,
        OutputBody::Text("wrong thread".into()),
    ));
    assert!(ui.model.overlay.is_none() && !ui.shows("wrong thread"));
}

#[test]
fn output_errors_are_local_and_retry_is_explicit() {
    use botd_client::{CommandError, protocol::ErrorCode};
    use botd_tui::OutputBody;
    let mut ui = omitted(40);
    ui.keys("o");
    for (message, reply) in [
        ("Output unavailable", Ok(None)),
        (
            "Access refused",
            Err(CommandError::Server {
                code: ErrorCode::Forbidden,
                message: "private".into(),
            }),
        ),
        (
            "Output exceeds server limit",
            Err(CommandError::Server {
                code: ErrorCode::TooLarge,
                message: "private".into(),
            }),
        ),
        ("Could not load output", Err(CommandError::OutcomeUnknown)),
    ] {
        let request = fetch(&mut ui);
        ui.send(Event::Output(request, OutputBody::received(reply)));
        assert!(
            ui.shows(message) && ui.shows("retry") && !ui.shows("private"),
            "{}",
            ui.screen()
        );
        assert_eq!(ui.effects, Vec::<Effect>::new());
    }
    let key = fetch(&mut ui);
    let result = botd_client::domain::ItemResult::Tool {
        output: serde_json::json!([{"type":"thinking","text":"private"},{"type":"text","text":format!("hello\u{1b}\u{7}world\n{}end","界".repeat(9000))}]),
        is_error: false,
    };
    ui.send(Event::Output(key, OutputBody::received(Ok(Some(result)))));
    assert!(
        ui.shows("hello  world") && !ui.shows("private"),
        "{}",
        ui.screen()
    );
    ui.keys("G");
    assert!(ui.shows("output truncated") && !ui.shows("end"));
    ui.keys("gg");
    assert!(ui.shows("hello  world"));
    ui.keys("<esc>");
    assert!(!ui.shows("hello  world"));
}

#[test]
fn output_requires_a_live_reader_and_does_not_survive_a_log_change() {
    let mut ui = omitted(120);
    let connected = |role, log| Status::Connected {
        server: "demo".into(),
        log_id: LogId::from_u128(log),
        role,
    };
    for role in [Role::Agent, Role::Unknown] {
        ui.status = connected(role, 1);
        ui.keys("o");
        assert!(ui.model.overlay.is_none());
    }
    ui.status = connected(Role::Observer, 1);
    ui.thread.as_mut().unwrap().sync = SyncState::Stale;
    ui.keys("o");
    assert!(ui.model.overlay.is_none());
    ui.thread.as_mut().unwrap().sync = SyncState::Live;
    ui.keys("o");
    let key = fetch(&mut ui);
    ui.status = connected(Role::Operator, 2);
    ui.send(Event::Output(
        key,
        botd_tui::OutputBody::Text("old log".into()),
    ));
    assert!(ui.model.overlay.is_none() && !ui.shows("old log"));
}

#[test]
fn a_tap_identifies_the_omitted_card_without_reading_it() {
    let mut ui = omitted(40);
    let (row, line) = ui
        .rows()
        .into_iter()
        .enumerate()
        .find(|(_, line)| line.contains("output omitted"))
        .unwrap();
    ui.tap(6, u16::try_from(row).unwrap());
    assert!(
        ui.shows("Read alpha.md") && ui.shows("fetch"),
        "{line}\n{}",
        ui.screen()
    );
    assert_eq!(ui.effects, Vec::<Effect>::new());
    assert_eq!(fetch(&mut ui).item, ItemId::from_u128(3));
}

#[test]
fn a_command_in_another_thread_cannot_receive_an_old_tool_answer() {
    use botd_client::domain::ItemResult;
    use botd_tui::OutputBody;
    let mut ui = omitted(120);
    ui.keys("o");
    let pending = fetch(&mut ui);
    ui.keys("<esc>");
    ui.model.screen = Screen::Thread(OTHER);
    let mut stream = ThreadStream::new(OTHER);
    let mut events = running("Run the example");
    events.push(ThreadEvent::ItemRecorded {
        turn: TURN,
        item: pending.item,
        content: HarnessContent::Command {
            command: "cargo test".into(),
        },
        outcome: Some(ItemOutcome {
            status: ClosedStatus::Completed,
            result: Some(ItemResult::Command {
                output: String::new(),
                exit_code: Some(0),
            }),
        }),
    });
    for event in &events {
        stream.apply(event, Timestamp(0)).unwrap();
    }
    ui.thread.as_mut().unwrap().mirror.as_mut().unwrap().stream = stream;
    ui.send(Event::Changed);
    ui.keys("o");
    let command = fetch(&mut ui);
    assert_eq!((command.thread, command.item), (OTHER, pending.item));
    ui.send(Event::Output(
        pending,
        OutputBody::Text("old thread".into()),
    ));
    assert!(ui.shows("Loading") && !ui.shows("old thread"));
    ui.send(Event::Output(
        command,
        OutputBody::received(Ok(Some(ItemResult::Command {
            output: "2 passed".into(),
            exit_code: Some(0),
        }))),
    ));
    assert!(ui.shows("2 passed") && ui.shows("$ cargo test"));
}

#[test]
fn center_filters_live_sessions_by_project_and_preserves_the_draft() {
    let mut ui = Ui::new(144, 30);
    ui.with_session(&running("draft a plan"));
    ui.keys("<down><enter>ikeep this");
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    let mut second = shell.projects[0].clone();
    second.id = ProjectId::from_u128(22);
    second.title = "Examples".into();
    second.root = "/examples".into();
    let mut t = shell_thread("Review changes");
    t.id = ThreadId::from_u128(21);
    t.project = second.id;
    t.status = ThreadStatus::Waiting;
    t.open_decisions = 1;
    shell.projects.push(second);
    shell.threads.push(t);
    ui.send(Event::Changed);
    assert!(ui.shows("Command Center") && ui.shows("Examples") && ui.shows("Tasks"));
    for (label, n) in [("All", "2"), ("Needs you", "1"), ("Working", "1")] {
        let line = ui.rows().into_iter().find(|l| l.contains(label)).unwrap();
        assert!(
            line.split(label)
                .nth(1)
                .unwrap()
                .trim_start()
                .starts_with(n),
            "{line}"
        );
    }
    ui.keys("<c-x>p<c-g>");
    assert!(ui.shows("Sessions by state"));
    ui.keys("<c-g><tab>");
    assert!(ui.shows("Review changes") && !ui.shows("+ New session"));
    ui.tap_text("Working");
    assert!(!ui.shows("Review changes"));
    ui.keys("<esc>!");
    assert_eq!(ui.model.draft().unwrap().text, "keep this!");
    ui.tap_text("Review changes");
    assert_eq!(ui.model.thread(), Some(ThreadId::from_u128(21)));
}

#[test]
fn offline_and_unknown_are_distinct_and_observers_cannot_start() {
    let mut ui = Ui::new(40, 23);
    ui.with_session(&running("draft"));
    if let Status::Connected { role, .. } = &mut ui.status {
        *role = Role::Observer;
    }
    ui.shell.mirror.as_mut().unwrap().shell.threads[0].status = ThreadStatus::Unknown;
    assert!(ui.shows("unknown") && !ui.shows("New session"));
    ui.keys("<tab><tab>");
    assert!(ui.shows("Working state unknown"));
    ui.shell.sync = SyncState::Stale;
    ui.send(Event::Changed);
    ui.keys("<tab><enter>");
    assert!(ui.shows("Sessions unavailable") && !ui.shows("say hi"));
    assert_eq!(ui.effects.len(), 0);
}

#[test]
fn message_columns_and_task_updates_survive_plain_terminals() {
    let mut ui = Ui::new(110, 24);
    with_bot_tasks(&mut ui);
    let mut events = running("Check the tree");
    if let ThreadEvent::TurnQueued { item, .. } = &mut events[1] {
        *item = ItemId::from_u128((37_800_000_u128 << 80) | 0x7000_8000_0000_0000_0000);
    }
    events.extend(reply("First point\nSecond point"));
    ui.set_thread(&events, vec![]);
    ui.keys("<down><enter>");
    assert!(
        ui.shows("10:30") && ui.shows("chief │ First point"),
        "{}",
        ui.screen()
    );
    assert_eq!(
        ui.find("Check the tree").unwrap().0,
        ui.find("Second point").unwrap().0
    );
    assert!(ui.shows("│  Tasks") && ui.shows("running the tests"));
    ui.model.look = botd_tui::Look {
        ascii: true,
        color: false,
    };
    let task = &mut ui.shell.mirror.as_mut().unwrap().shell.tasks[0];
    task.phase = botd_client::domain::TaskPhase::Queued;
    task.doing = None;
    ui.send(Event::Changed);
    assert!(
        ui.shows("queued") && ui.shows(" Tasks") && !ui.shows("│"),
        "{}",
        ui.screen()
    );
}

#[test]
fn slash_is_local_until_an_explicit_choice_and_paths_remain_messages() {
    let mut ui = Ui::new(148, 32);
    ui.with_session(&running("sample"));
    ui.keys("<down><enter>i/");
    assert!(ui.shows("/sessions") && ui.shows("Command Center") && ui.shows("Tasks"));
    ui.keys("<down><esc>draft /help https://example.org");
    assert_eq!(
        ui.model.draft().unwrap().text,
        "draft /help https://example.org"
    );
    ui.keys("<c-u>/tmp/example<enter>");
    assert!(
        matches!(ui.effects.last(),Some(Effect::Send{command:Command::Message(s),..}) if s=="/tmp/example")
    );
    ui.effects.clear();
    ui.keys("/keys:<esc>/local:help<enter>");
    assert!(ui.shows("Keys"), "{}", ui.screen());
    ui.keys("<esc>/help<c-v>");
    assert_eq!(ui.model.draft().unwrap().text, "/help");
    assert_eq!(ui.effects.len(), 0);
}

#[test]
fn slash_guards_writes_and_obsolete_context() {
    let mut ui = Ui::new(40, 25);
    ui.with_session(&running("sample"));
    ui.keys("<down><enter>i/daemon:stop<enter>");
    assert!(
        ui.shows("confirm") && ui.effects.is_empty(),
        "{}",
        ui.screen()
    );
    ui.keys("<esc>/interrupt<enter><enter>");
    assert!(matches!(
        ui.effects.last(),
        Some(Effect::Send {
            command: Command::Interrupt(TURN),
            ..
        })
    ));
    ui.effects.clear();
    ui.keys("/stop<enter>");
    if let Status::Connected { role, .. } = &mut ui.status {
        *role = Role::Observer;
    }
    ui.keys("<enter>");
    assert_eq!(ui.effects.len(), 0);
    ui.keys("/daemon:");
    assert!(!ui.shows("/interrupt") && !ui.shows("/send"));
    ui.keys("<esc>/harness:");
    assert!(ui.shows("No harness catalog"));
}

#[test]
fn leader_preserves_drafts_and_never_selects_a_pending_answer() {
    for w in [40, 100, 148] {
        let mut ui = Ui::new(w, 30);
        ui.with_session(&running("example"));
        ui.keys("<down><enter>inote<c-x>");
        assert!(ui.shows("Ctrl+X / Composer") && ui.shows("Esc cancel"));
        ui.keys("z<c-x><esc>");
        assert_eq!(ui.model.draft().unwrap().text, "note");
        ui.keys("<c-x>k");
        let mut events = running("example");
        events.push(approval());
        ui.set_thread(&events, vec![]);
        ui.keys("<c-x>");
        assert!(
            ui.shows("Allow this command?") && ui.shows("This pane"),
            "{}",
            ui.screen()
        );
        ui.keys("1");
        assert!(!ui.model.panes && ui.effects.is_empty());
        ui.keys("<c-x>");
        ui.tap_text("Open Command Center");
        assert!(matches!(
            ui.model.overlay,
            Some(botd_tui::Overlay::Picker(_))
        ));
    }
}

#[test]
fn prefix_home_end_and_slash_navigation_use_the_current_pane() {
    let mut ui = Ui::new(100, 24);
    let mut events = running("heights");
    events.extend(reply(&"example\n".repeat(60)));
    ui.with_session(&events);
    ui.keys("<down><enter><c-x><home>");
    assert!(ui.model.scroll > 0);
    ui.keys("<c-x><end>");
    assert_eq!(ui.model.scroll, 0);
    ui.keys("i/<down><up><enter>");
    assert!(ui.shows("Command Center"));
    assert_eq!(ui.effects.len(), 0);
}

#[test]
fn compact_tasks_and_composer_keep_the_same_geometry_for_keys_and_taps() {
    let mut ui = Ui::new(148, 32);
    with_bot_tasks(&mut ui);
    ui.keys("<down><enter>iWrite a note");
    let (x, y) = ui.find("Write a note").unwrap();
    let terminal = ui.terminal();
    let buf = terminal.backend().buffer();
    for row in y - 1..=y + 1 {
        assert_eq!(buf[(x, row)].bg, Color::Black);
    }
    assert_eq!(buf[(x, y)].fg, Color::White);
    assert!(!ui.screen().contains(['╭', '╮', '╰', '╯', '┌', '┐', '┘']));
    assert_eq!(
        ui.find("Tidy the docs").unwrap().1,
        ui.find("done").unwrap().1
    );
    ui.send(Event::Resize(40, 8));
    assert!(ui.shows("Write a note"));
    let (_, at) = ui.find("Write a note").unwrap();
    assert_eq!(at + 1, ui.find("INSERT").unwrap().1);
    ui.model.look = botd_tui::Look {
        ascii: true,
        color: false,
    };
    ui.send(Event::Resize(40, 26));
    assert!(ui.shows("> Write a note"));
    for c in &ui.terminal().backend().buffer().content {
        assert_eq!((c.fg, c.bg), (Color::Reset, Color::Reset));
    }
    ui.keys("<c-x>l");
    ui.tap_text("Tidy the docs");
    assert!(ui.shows("d Details"));
}

#[test]
fn badges_fit_whole_and_long_actor_names_do_not_get_sliced() {
    let mut ui = Ui::new(80, 26);
    with_bot_tasks(&mut ui);
    ui.shell.mirror.as_mut().unwrap().shell.bots[0].name = "longer-agent".into();
    let mut events = running("check");
    events.extend(reply("fixture reply"));
    ui.set_thread(&events, vec![]);
    ui.keys("<down><enter>");
    assert!(
        ui.shows("longer-agent") && ui.shows("fixture reply"),
        "{}",
        ui.screen()
    );
    ui.keys("i");
    for width in 6..=18 {
        ui.send(Event::Resize(width, 26));
        assert_eq!(ui.shows(" INSERT "), width >= 8, "{}", ui.screen());
        if width < 8 {
            assert!(!ui.shows(" INS"));
        }
        ui.keys("<c-x>");
        assert_eq!(ui.shows(" ^X PANES "), width >= 10, "{}", ui.screen());
        if width < 10 {
            assert!(!ui.shows("^X PA"));
        }
        ui.keys("<esc>");
    }
}

#[test]
fn shallow_slash_query_survives_resize_without_dispatch() {
    let mut ui = Ui::new(60, 8);
    ui.with_session(&running("demo"));
    ui.keys("<down><enter>i/help");
    ui.send(Event::Resize(60, 5));
    ui.keys("<enter>");
    assert!(ui.shows("/help"), "{}", ui.screen());
    assert_eq!(ui.effects.len(), 0);
    ui.send(Event::Resize(60, 8));
    ui.keys("<enter>");
    assert!(ui.shows("Keys"), "{}", ui.screen());
    ui.keys("<esc>retained");
    assert_eq!(ui.model.draft().unwrap().text, "retained");
}

#[test]
fn center_keeps_the_highlighted_thread_when_a_decision_moves_another_row() {
    for notify in [false, true] {
        let mut ui = Ui::new(144, 28);
        ui.with_session(&running("example"));
        let mut other = shell_thread("Other review");
        other.id = OTHER;
        ui.shell.mirror.as_mut().unwrap().shell.threads.push(other);
        ui.send(Event::Changed);
        ui.keys("<down>");
        assert!(ui.shows("> say hi"), "{}", ui.screen());
        let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
        shell.threads[1].open_decisions = 1;
        shell.decisions.push(decision(OTHER));
        if notify {
            ui.send(Event::Changed);
            assert!(ui.shows("> say hi"), "{}", ui.screen());
        }
        ui.keys("<enter>");
        assert_eq!(ui.model.thread(), Some(THREAD));
        assert_eq!(ui.effects.len(), 0);
    }
}

#[test]
fn a_vanished_center_target_does_not_open_the_replacement() {
    let mut ui = Ui::new(100, 24);
    ui.with_session(&running("demo"));
    ui.keys("<down>");
    ui.shell.mirror.as_mut().unwrap().shell.threads[0].id = OTHER;
    ui.send(Event::Changed);
    ui.keys("<enter><enter>");
    assert_eq!(ui.model.thread(), None);
    ui.keys("<up><enter>");
    assert_eq!(ui.model.thread(), Some(OTHER));
}

#[test]
fn unavailable_tasks_cannot_open_cached_decisions_menus_details_or_chats() {
    for sync in [
        SyncState::Stale,
        SyncState::Syncing,
        SyncState::Failed("offline".into()),
    ] {
        for keys in ["", "<enter>", "d"] {
            let mut ui = Ui::new(120, 30);
            with_bot_tasks(&mut ui);
            ui.keys("<down><enter><c-x>l");
            ui.keys(keys);
            ui.shell.sync = sync.clone();
            ui.keys("<enter>");
            assert!(
                ui.model.overlay.is_none() && ui.shows("Tasks unavailable"),
                "{}",
                ui.screen()
            );
            ui.shell
                .mirror
                .as_mut()
                .unwrap()
                .shell
                .decisions
                .push(decision(OTHER));
            ui.send(Event::Changed);
            ui.keys("<enter>dc");
            assert!(ui.model.overlay.is_none(), "{}", ui.screen());
            assert_eq!(ui.model.thread(), Some(THREAD));
            assert_eq!(ui.effects.len(), 0);
        }
    }
}

#[test]
fn disconnected_tasks_wait_for_a_current_snapshot() {
    let mut ui = Ui::new(120, 24);
    with_bot_tasks(&mut ui);
    ui.keys("<down><enter><c-x>l");
    let status = ui.status.clone();
    ui.status = Status::Connecting;
    ui.keys("<enter>d");
    assert!(ui.shows("Tasks unavailable") && ui.model.overlay.is_none());
    ui.status = status;
    ui.shell.mirror.as_mut().unwrap().shell.tasks[0].title = "Replacement work".into();
    ui.send(Event::Changed);
    assert!(ui.shows("Replacement work"));
    ui.keys("<enter>");
    assert!(ui.shows("d Details"));
    assert_eq!(ui.effects.len(), 0);
}

#[test]
fn stale_center_click_never_opens_the_new_occupant() {
    let mut ui = Ui::new(144, 28);
    ui.with_session(&running("example"));
    let mut other = shell_thread("Other review");
    other.id = OTHER;
    ui.shell.mirror.as_mut().unwrap().shell.threads.push(other);
    ui.send(Event::Changed);
    ui.keys("<down>");
    let (x, y) = ui.find("> say hi").unwrap();
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.threads[1].open_decisions = 1;
    shell.decisions.push(decision(OTHER));
    ui.tap(x + 2, y);
    assert_eq!(ui.model.thread(), None, "{}", ui.screen());
    assert_eq!(ui.effects.len(), 0);
    ui.send(Event::Changed);
    ui.tap_text("> say hi");
    assert_eq!(ui.model.thread(), Some(THREAD));
}

#[test]
fn mode_chip_includes_both_padding_cells_and_reaches_the_right_edge() {
    for (width, height, right) in [(148, 32, 114), (100, 24, 66), (40, 26, 40), (60, 8, 60)] {
        let mut ui = Ui::new(width, height);
        ui.with_session(&running("example"));
        ui.keys("<down><enter>iDraft");
        for (key, label) in [("", "INSERT"), ("<esc>", "NORMAL")] {
            ui.keys(key);
            let (x, y) = ui.find(label).unwrap();
            assert_eq!(x + 7, right);
            assert_eq!(ui.find("Draft").unwrap().1 + 1, y);
            let terminal = ui.terminal();
            let buf = terminal.backend().buffer();
            assert_eq!(buf[(x - 2, y)].bg, Color::Black);
            for col in x - 1..right {
                assert_eq!(buf[(col, y)].bg, Color::DarkGray);
            }
            for col in [x - 1, right - 1] {
                assert_eq!(buf[(col, y)].symbol(), " ");
            }
        }
    }
}

#[test]
fn task_gap_ignores_taps_and_the_marker_does_not_move_titles() {
    let mut ui = Ui::new(148, 30);
    with_bot_tasks(&mut ui);
    ui.keys("<down><enter>iDraft");
    let (x, y) = ui.find("Tidy the docs").unwrap();
    assert!(
        ui.rows()[usize::from(y - 1)]
            .chars()
            .skip(116)
            .all(|c| c == ' ')
    );
    let before = ui.screen();
    ui.tap(x, y - 1);
    assert_eq!(before, ui.screen());
    assert_eq!(ui.effects.len(), 0);
    ui.keys("<c-x>lj");
    assert_eq!(ui.find("Tidy the docs"), Some((x, y)));
    assert!(ui.shows("> ✓ Tidy the docs"));
    let terminal = ui.terminal();
    let buf = terminal.backend().buffer();
    for col in x - 4..x - 4 + 30 {
        assert_eq!(buf[(col, y)].bg, Color::Black);
        assert_eq!(buf[(col, y - 1)].bg, Color::Reset);
    }
    ui.send(Event::Resize(100, 12));
    assert!(ui.shows("> ✓ Tidy the docs"), "{}", ui.screen());
    let (_, short) = ui.find("Tidy the docs").unwrap();
    assert_ne!(ui.rows()[usize::from(short - 1)].trim(), "");
    ui.tap_text("Tidy the docs");
    assert!(ui.shows("> d Details"));
}

#[test]
fn session_band_spans_the_row_and_message_gaps_break_the_rule() {
    let mut ui = Ui::new(148, 26);
    with_bot_tasks(&mut ui);
    let mut events = running("Check widths");
    events.extend(reply("Start here with several words that must run beyond the available line length and wrap safely."));
    ui.set_thread(&events, vec![]);
    ui.keys("<down><enter>");
    let (x, y) = ui.find("Start here").unwrap();
    let (marker, row) = ui.find("> chief").unwrap();
    let term = ui.terminal();
    let buf = term.backend().buffer();
    assert_eq!(buf[(x - 2, y - 1)].symbol(), " ");
    for line in [y - 2, y, y + 1] {
        assert_eq!(buf[(x - 2, line)].symbol(), "│");
    }
    for col in marker..marker + 29 {
        assert_eq!(buf[(col, row)].bg, Color::Black);
    }
    ui.shell.mirror.as_mut().unwrap().shell.tasks[2].title = "文書の整理".into();
    ui.send(Event::Changed);
    let (end, row) = ui.find("done").unwrap();
    assert_eq!(end, 147 - 4);
    let term = ui.terminal();
    let buf = term.backend().buffer();
    for (x, s) in (121..131).step_by(2).zip("文書の整理".chars()) {
        assert_eq!(buf[(x, row)].symbol(), s.to_string());
    }
}

#[test]
fn unavailable_mirrors_hide_private_content_and_block_approvals_and_messages() {
    for state in [
        SyncState::Syncing,
        SyncState::Stale,
        SyncState::Failed("private diagnostic".into()),
    ] {
        for shell in [false, true] {
            let mut ui = Ui::new(120, 30);
            let mut events = running("private prompt");
            events.push(approval());
            ui.with_session(&events);
            ui.keys("<down><enter>");
            assert!(ui.shows("private prompt"));
            if shell {
                ui.shell.sync = state.clone();
            } else {
                ui.thread.as_mut().unwrap().sync = state.clone();
            }
            ui.send(Event::Changed);
            assert!(!ui.shows("private prompt") && !ui.shows("private diagnostic"));
            assert!(!ui.shows("Allow this command?"));
            if shell {
                assert_eq!(ui.wanted(), botd_tui::Wanted::default());
            }
            ui.keys("1ihold this<enter>");
            assert_eq!(ui.effects, Vec::<Effect>::new());
            assert_eq!(ui.model.draft().unwrap().text, "hold this");
        }
    }
}

#[test]
fn an_observer_cannot_answer_or_interrupt_a_live_request() {
    let mut ui = Ui::new(120, 30);
    let mut events = running("review changes");
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>");
    if let Status::Connected { role, .. } = &mut ui.status {
        *role = Role::Observer;
    }
    ui.keys("1<c-c>");
    assert!(ui.effects.is_empty(), "{:?}", ui.effects);
}

#[test]
fn a_delayed_output_reply_stays_hidden_after_the_shell_is_refused() {
    let mut ui = omitted(120);
    ui.keys("o");
    let key = fetch(&mut ui);
    ui.shell.sync = SyncState::Failed("private diagnostic".into());
    ui.send(Event::Output(
        key,
        botd_tui::OutputBody::Text("sensitive result".into()),
    ));
    assert!(ui.model.overlay.is_none());
    ui.shell.sync = SyncState::Live;
    ui.send(Event::Changed);
    assert!(!ui.shows("sensitive result"));
    assert_eq!(ui.effects, Vec::<Effect>::new());
}

#[test]
fn a_draft_waits_for_an_explicit_send_after_a_transient_disconnect() {
    let mut ui = Ui::new(100, 30);
    ui.with_session(&running("example"));
    ui.keys("<down><enter>ihold this");
    let status = ui.status.clone();
    ui.status = Status::Disconnected {
        reason: "offline".into(),
    };
    ui.keys("<enter>");
    assert!(!ui.shows("example"));
    ui.status = status;
    ui.send(Event::Changed);
    assert_eq!(ui.effects, Vec::<Effect>::new());
    assert_eq!(ui.model.draft().unwrap().text, "hold this");
    ui.keys("<enter>");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Message("hold this".into())
        }]
    );
}

#[test]
fn disconnected_and_read_only_clients_drop_queued_notification_content() {
    for status in [
        Status::Disconnected {
            reason: "offline".into(),
        },
        Status::Connected {
            server: "botd".into(),
            role: Role::Observer,
            log_id: LogId::from_u128(1),
        },
    ] {
        let mut ui = Ui::new(120, 30);
        ui.with_session(&running("example"));
        ui.status = status;
        let notice = serde_json::from_str(
            r#"{"event":"decision","at":1780308001123,"title":"private message","bot":"scout"}"#,
        )
        .unwrap();
        ui.send(Event::Notified(notice));
        assert!(!ui.shows("private message"));
    }
}

#[test]
fn an_unconfirmed_message_never_reenters_the_sendable_draft() {
    for starting in [false, true] {
        let mut ui = Ui::new(120, 30);
        if starting {
            start_session(&mut ui, "do this once");
        } else {
            ui.with_session(&running("example"));
            ui.keys("<down><enter>ido this once<enter>");
        }
        assert_eq!(ui.effects.len(), 1);
        ui.send(Event::Failed("unrelated tool error".into()));
        ui.send(Event::MessageUnconfirmed {
            starting: starting.then(|| HOME.to_owned()),
        });
        assert!(ui.shows("Send unconfirmed"));
        assert!(ui.model.draft().is_none_or(|d| d.text.is_empty()));
        ui.keys("<enter>");
        assert_eq!(ui.effects.len(), 1);
    }
}

#[test]
fn plain_tabs_switch_by_thread_keep_drafts_and_close_without_stopping_work() {
    let mut ui = Ui::new(120, 30);
    with_bot_tasks(&mut ui);
    ui.keys("chief<enter>iwork in progress<c-x>pread the login<c-t>");
    let worker = ThreadId::from_u128(81);
    assert_eq!(ui.model.screen, Screen::Thread(worker));
    let header = ui.screen().lines().next().unwrap().to_owned();
    assert!(
        header.contains("chief") && header.contains("Read the login"),
        "{header}"
    );
    ui.keys("<c-x>[");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    assert_eq!(ui.model.draft().unwrap().text, "work in progress");
    ui.keys("<c-x>]");
    assert_eq!(ui.model.screen, Screen::Thread(worker));
    ui.tap_text("chief");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    ui.keys("pread the login<c-t><c-x>c");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
    assert_eq!(ui.model.draft().unwrap().text, "work in progress");
    assert_eq!(ui.effects, [] as [Effect; 0]);
    assert!(!ui.model.quit);
}

#[test]
fn plain_tabs_never_follow_a_reused_title_or_an_archived_thread() {
    let mut ui = Ui::new(46, 18);
    with_bot_tasks(&mut ui);
    ui.keys("chief<enter>pread the login<c-t>");
    let shell = &mut ui.shell.mirror.as_mut().unwrap().shell;
    shell.threads[0].archived = true;
    shell.threads[2].title = "chief".into();
    ui.keys("<c-x>[");
    assert_eq!(ui.model.screen, Screen::Thread(ThreadId::from_u128(81)));
    assert!(!ui.screen().lines().next().unwrap().contains("chief"));
    assert_eq!(ui.effects, [] as [Effect; 0]);
}

#[test]
fn narrow_task_pane_covers_tab_hit_targets() {
    let mut ui = Ui::new(46, 18);
    with_bot_tasks(&mut ui);
    ui.keys("chief<enter>pread the login<c-t>t");
    assert!(ui.shows("Decisions"), "{}", ui.screen());
    ui.tap(4, 0);
    assert_eq!(ui.model.screen, Screen::Thread(ThreadId::from_u128(81)));
    ui.keys("<esc>");
    ui.tap_text("chief");
    assert_eq!(ui.model.screen, Screen::Thread(THREAD));
}

#[test]
fn a_short_terminal_shows_the_whole_file_path_above_the_answer_keys() {
    let path = format!("src/{}lib.rs", "client/".repeat(16));
    let mut events = running("review this project");
    events.push(ThreadEvent::RequestOpened {
        turn: TURN,
        request: REQUEST,
        details: RequestDetails::Approval {
            action: ApprovalAction::FileRead,
            summary: format!("Send {path} from this project to Codex once?"),
            options: vec![
                option("accept", "Read once"),
                option("decline", "Deny"),
                option("cancel", "Cancel turn"),
            ],
        },
    });
    for (width, height) in [(40, 16), (48, 16), (62, 18), (64, 20)] {
        let mut ui = Ui::new(width, height);
        ui.with_session(&events);
        ui.keys("<down><enter>");
        let screen = ui.screen();
        let flat = screen.split_whitespace().collect::<String>();
        assert!(flat.contains(&path), "{screen}");
        assert!(ui.shows("Allow this file read?"), "{screen}");
        for label in ["1 Read once", "2 Deny", "3 Cancel turn"] {
            assert!(ui.shows(label), "{screen}");
        }
        ui.tap_text("2 Deny");
        assert_eq!(
            ui.effects,
            [Effect::Send {
                thread: THREAD,
                command: Command::Answer {
                    request: REQUEST,
                    answer: RequestAnswer::Choose {
                        option: "decline".into()
                    }
                }
            }]
        );
    }
}

#[test]
fn a_resolved_request_cannot_push_the_final_reply_off_the_bottom() {
    let mut events = running("review this project");
    for id in [REQUEST, SECOND] {
        let mut read = approval();
        let ThreadEvent::RequestOpened {
            request,
            details: RequestDetails::Approval {
                summary, action, ..
            },
            ..
        } = &mut read
        else {
            unreachable!()
        };
        *request = id;
        *action = ApprovalAction::FileRead;
        *summary = format!(
            "Send src/{}lib.rs from this project to Codex once?",
            "client/".repeat(16)
        );
        events.push(read);
        events.push(ThreadEvent::RequestResolved {
            turn: TURN,
            request: id,
            resolution: botd_client::domain::RequestResolution::Answered {
                answer: RequestAnswer::Choose {
                    option: "deny".to_owned(),
                },
            },
        });
    }
    events.extend(reply("Review complete"));
    let mut ui = Ui::new(48, 16);
    ui.with_session(&events);
    ui.keys("<down><enter>");
    assert!(ui.shows("Review complete"), "{}", ui.screen());
    assert!(ui.shows("answered: Deny"), "{}", ui.screen());
    assert!(!ui.shows("1 Allow"));
}

#[test]
fn review_reads_a_long_request_from_the_top_without_answering() {
    let mut ui = Ui::new(48, 16);
    let mut events = running("review this proposal");
    let lines = "    keep indentation\n".repeat(30);
    events.push(ThreadEvent::RequestOpened {
        turn: TURN,
        request: REQUEST,
        details: RequestDetails::Approval {
            action: ApprovalAction::FileChange,
            summary: format!("first line of the proposal\n{lines}last line of the proposal"),
            options: vec![option("accept", "Create file"), option("decline", "Deny")],
        },
    });
    ui.with_session(&events);
    ui.keys("<down><enter>");
    assert!(!ui.shows("first line of the proposal"));
    ui.keys("v");
    assert!(
        ui.shows("Review") && ui.shows("first line of the proposal"),
        "{}",
        ui.screen()
    );
    ui.keys("1G");
    assert!(ui.shows("last line of the proposal"), "{}", ui.screen());
    ui.keys("2gg");
    assert!(ui.shows("first line of the proposal"));
    assert_eq!(ui.effects, [] as [Effect; 0]);
    ui.keys("<esc>2");
    assert_eq!(
        ui.effects,
        [Effect::Send {
            thread: THREAD,
            command: Command::Answer {
                request: REQUEST,
                answer: RequestAnswer::Choose {
                    option: "decline".into()
                }
            }
        }]
    );
}

#[test]
fn a_request_review_closes_when_the_live_request_disappears() {
    let mut ui = Ui::new(100, 30);
    let mut events = running("check a command");
    events.push(approval());
    ui.with_session(&events);
    ui.keys("<down><enter>");
    ui.tap_text("review");
    assert!(ui.shows("Review") && ui.shows("ls -la"));
    ui.thread.as_mut().unwrap().sync = SyncState::Stale;
    ui.send(Event::Changed);
    assert!(ui.model.overlay.is_none());
    assert!(!ui.shows("ls -la"));
    ui.keys("1");
    assert_eq!(ui.effects, [] as [Effect; 0]);
}

#[test]
fn a_model_choice_is_separate_from_the_first_message() {
    let mut ui = Ui::new(52, 18);
    ui.keys("<enter>check this<c-x>M");
    assert!(ui.shows("profile/model"), "{}", ui.screen());
    ui.keys("work/vendor/model<enter>");
    assert!(ui.shows("work/vendor/model"), "{}", ui.screen());
    assert!(ui.shows("check this"));
    assert_eq!(ui.effects, Vec::<Effect>::new());
    ui.keys("<enter>");
    assert!(
        matches!(&ui.effects[..], [Effect::Start {prompt, selection: Some(selected), ..}] if prompt == "check this" && selected == "work/vendor/model")
    );
}

#[test]
fn a_model_picker_keeps_the_draft_on_invalid_input_and_cancellation() {
    let mut ui = Ui::new(48, 16);
    ui.keys("<enter>existing prompt<c-x>Mwork<enter>");
    assert!(ui.shows("Enter profile/model"), "{}", ui.screen());
    ui.keys("/model<enter>");
    assert!(ui.shows("work/model"));
    ui.keys("<c-x>Mother/choice<esc>");
    assert!(ui.shows("work/model"));
    assert_eq!(ui.effects, Vec::<Effect>::new());
    ui.keys("<enter>");
    ui.send(Event::StartFailed {
        root: HOME.to_owned(),
        reason: "unavailable profile".into(),
    });
    assert_eq!(ui.model.draft().unwrap().text, "existing prompt");
    assert_eq!(
        ui.model.focus,
        botd_tui::Focus::Composer(botd_tui::Mode::Insert)
    );
    assert!(ui.shows("work/model"));
    ui.keys("<c-x>M");
    ui.tap_text("Use project default");
    assert!(ui.model.overlay.is_none(), "{}", ui.screen());
    assert!(ui.shows("project default"));
    ui.keys("<enter>");
    assert!(
        matches!(&ui.effects[..], [Effect::Start { selection: Some(_), .. },
        Effect::Start { selection: None, prompt, .. }] if prompt == "existing prompt")
    );
}

#[test]
fn a_model_choice_needs_a_live_operator_and_ends_with_its_session() {
    let mut ui = Ui::new(88, 23);
    ui.keys("<enter>run<c-x>M");
    ui.send(Event::Paste("work/selected".into()));
    let status = ui.status.clone();
    ui.status = Status::Disconnected {
        reason: "offline".into(),
    };
    ui.keys("<enter>");
    assert_eq!(ui.effects, Vec::<Effect>::new());
    assert!(ui.model.overlay.is_some());
    ui.status = status;
    ui.send(Event::Changed);
    ui.tap_text("Use for this session");
    ui.keys("<enter>");
    assert!(
        matches!(&ui.effects[..], [Effect::Start {selection: Some(s), ..}] if s == "work/selected")
    );
    ui.send(Event::Started {
        root: HOME.to_owned(),
        thread: THREAD,
    });
    ui.with_session(&running("run"));
    ui.keys("<c-x>M");
    assert!(ui.model.overlay.is_none());
    ui.keys("<c-x>p<enter>");
    assert!(ui.shows("project default"), "{}", ui.screen());
}

#[test]
fn a_late_failure_returns_the_prompt_and_model_to_the_right_project() {
    let mut ui = Ui::new(98, 30);
    ui.keys("<enter><c-x>Mwork/first<enter>first draft<enter>");
    ui.keys("<c-x>p<enter>");
    assert!(ui.model.draft_key().is_none());
    ui.keys("<enter>");
    assert_eq!(ui.effects.len(), 1);
    ui.keys("<c-x>p/tmp/second<enter><c-x>Mtest/second<enter>second draft");
    ui.send(Event::StartFailed {
        root: HOME.to_owned(),
        reason: "unavailable".into(),
    });
    assert_eq!(ui.model.draft().unwrap().text, "second draft");
    assert!(ui.shows("test/second"), "{}", ui.screen());
    ui.keys("<c-x>p<enter>");
    assert_eq!(ui.model.draft().unwrap().text, "first draft");
    assert!(ui.shows("work/first"));
}

#[test]
fn a_long_model_shows_the_ending_but_sends_the_whole_choice() {
    let mut ui = Ui::new(44, 19);
    ui.keys("<enter>message<c-x>M");
    let name = format!("work/{}-large", "vendor/".repeat(10));
    ui.send(Event::Paste(name.clone()));
    assert!(ui.shows("-large"), "{}", ui.screen());
    ui.keys("<enter><enter>");
    assert!(
        matches!(&ui.effects[..], [Effect::Start {selection: Some(selected), ..}] if *selected == name)
    );
}

fn agent_approval(width: u16) -> Ui {
    use botd_client::domain::{Gate, GatedTool, Hops};
    let mut ui = Ui::new(width, 24);
    ui.with_session(&running("say hi"));
    let gate = Gate {
        tool: GatedTool::StartWorker,
        arguments: serde_json::json!({"prompt":"review"}),
        hops: Hops::ZERO,
    };
    let text = format!("Worker for chief\n{}\nEnd of prompt", "text\n".repeat(50));
    let mut decision = raised(3, THREAD, DecisionKind::Approval { gate }, &text, 123);
    decision.options = vec!["approve".into(), "deny".into()];
    ui.shell
        .mirror
        .as_mut()
        .unwrap()
        .shell
        .agent_decisions
        .push(decision);
    ui.keys("<down><enter><c-x>l<enter>");
    ui
}

fn agent_choice(option: &str) -> Effect {
    Effect::Send {
        thread: THREAD,
        command: Command::Decide {
            decision: DecisionId::from_u128(3),
            answer: DecisionAnswer::Choose {
                option: option.into(),
            },
        },
    }
}

#[test]
fn agent_approval_at_phone_width_reviews_the_whole_step_and_confirms_once() {
    let mut ui = agent_approval(40);
    assert!(
        ui.shows("start_worker") && ui.shows("Worker for chief"),
        "{}",
        ui.screen()
    );
    ui.keys("1<enter>G");
    assert!(ui.shows("End of prompt"), "{}", ui.screen());
    ui.keys("gga");
    assert!(
        ui.shows("Approve?") && ui.shows("Worker for chief"),
        "{}",
        ui.screen()
    );
    assert_eq!(ui.effects, Vec::<Effect>::new());
    ui.send(Event::Key(KeyEvent::new_with_kind(
        KeyCode::Enter,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    )));
    assert_eq!(ui.effects, Vec::<Effect>::new());
    ui.keys("<enter>a<enter>");
    assert_eq!(ui.effects, [agent_choice("approve")]);
    ui.send(Event::DecisionFailed {
        thread: THREAD,
        decision: DecisionId::from_u128(3),
        unknown: true,
        reason: "uncertain".into(),
    });
    ui.keys("<esc><c-x>l<enter>d<enter>");
    assert!(ui.shows("Unconfirmed"), "{}", ui.screen());
    assert_eq!(ui.effects, [agent_choice("approve")]);
}

#[test]
fn agent_approval_accepts_a_tapped_denial_and_unlocks_after_definite_failure() {
    let mut ui = agent_approval(110);
    ui.tap_text("deny");
    assert!(ui.shows("Deny?"), "{}", ui.screen());
    assert_eq!(ui.effects, Vec::<Effect>::new());
    ui.tap_text("confirm");
    assert_eq!(ui.effects, [agent_choice("deny")]);
    ui.send(Event::DecisionFailed {
        thread: THREAD,
        decision: DecisionId::from_u128(3),
        unknown: false,
        reason: "rejected".into(),
    });
    ui.keys("<enter>");
    assert_eq!(ui.effects, [agent_choice("deny")]);
    ui.keys("d<enter>");
    assert_eq!(ui.effects, [agent_choice("deny"), agent_choice("deny")]);
}

#[test]
fn agent_approval_closes_on_changed_question_disconnect_role_or_removal() {
    for change in 0..4 {
        let mut ui = agent_approval(100);
        ui.keys("a");
        assert!(ui.shows("Approve?"));
        let decisions = &mut ui.shell.mirror.as_mut().unwrap().shell.agent_decisions;
        match change {
            0 => decisions[0].question.push_str("other"),
            1 => ui.shell.sync = SyncState::Stale,
            2 => {
                if let Status::Connected { role, .. } = &mut ui.status {
                    *role = Role::Observer;
                }
            }
            _ => decisions.clear(),
        }
        ui.keys("<enter>");
        assert!(ui.model.overlay.is_none());
        assert_eq!(ui.effects, Vec::<Effect>::new());
    }
}

#[test]
fn agent_approval_is_read_only_for_an_observer() {
    let mut ui = agent_approval(100);
    ui.keys("<esc>");
    if let Status::Connected { role, .. } = &mut ui.status {
        *role = Role::Observer;
    }
    ui.keys("<c-x>l<enter>Ga<enter>d<enter>");
    assert!(
        ui.shows("Read only") && ui.shows("End of prompt"),
        "{}",
        ui.screen()
    );
    assert_eq!(ui.effects, Vec::<Effect>::new());
}

#[test]
fn agent_approval_resize_clears_selection_and_tiny_views_cannot_confirm() {
    let mut ui = agent_approval(110);
    ui.keys("Ga");
    ui.send(Event::Resize(40, 24));
    ui.keys("<enter>");
    assert!(
        ui.shows("Worker for chief") && !ui.shows("Approve?"),
        "{}",
        ui.screen()
    );
    ui.send(Event::Resize(20, 3));
    ui.keys("a<enter>d<enter>");
    assert_eq!(ui.effects, Vec::<Effect>::new());
}

#[test]
fn agent_approval_rejects_changed_arguments_and_unknown_tools() {
    let mut ui = agent_approval(100);
    ui.keys("a");
    let decision = &mut ui.shell.mirror.as_mut().unwrap().shell.agent_decisions[0];
    let DecisionKind::Approval { gate } = &mut decision.kind else {
        panic!()
    };
    gate.arguments = serde_json::json!({"prompt":"other"});
    ui.keys("<enter>");
    assert!(ui.model.overlay.is_none());
    let decision = &mut ui.shell.mirror.as_mut().unwrap().shell.agent_decisions[0];
    let DecisionKind::Approval { gate } = &mut decision.kind else {
        panic!()
    };
    gate.tool = botd_client::domain::GatedTool::Unknown;
    ui.keys("<c-x>l<enter>a<enter>");
    assert!(ui.shows("Read only"));
    assert_eq!(ui.effects, Vec::<Effect>::new());
}
