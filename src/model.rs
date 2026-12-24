//! The TUI's state, the events that change it and the effects it asks for.
//!
//! The model holds only what the user did: what is on screen, where focus
//! is, cursors, drafts. What the server holds is read from the client's
//! mirrors each time, through [`Data`], and never copied in.

use std::collections::{HashMap, HashSet};

use botd_client::domain::{DecisionAnswer, DecisionId, RequestAnswer, RequestId, ThreadId, TurnId};
use botd_client::{ShellMirror, Status, ThreadMirror, View};
use ratatui::crossterm::event::{KeyEvent, MouseEvent};

use crate::tasks::{CardId, Target};
use crate::theme::Look;
use crate::tools::{Folder, Launch, ToolKind, Tools};
use crate::{OutputBody, OutputRequest};

/// Where the main pane is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Nothing chosen yet.
    Empty,
    /// A session not yet created: it is created with its first message.
    Draft { root: String },
    /// A session the server has.
    Thread(ThreadId),
}

/// Which pane keys go to when no overlay is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Transcript,
    Composer(Mode),
    Side,
}

/// The composer's vim mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Insert,
    Normal,
    /// Selecting from `anchor`, a byte offset, to the cursor: characters,
    /// or whole lines when `lines`.
    Visual {
        anchor: usize,
        lines: bool,
    },
}

/// What floats over the panes, taking keys first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// Review an agent approval against the same live shell and connection.
    Approval {
        thread: ThreadId,
        decision: DecisionId,
        status: Status,
        fingerprint: [u8; 32],
        scroll: usize,
        choice: Option<bool>,
    },
    /// Read the current request from its live mirror. Never cache its text.
    Review {
        thread: ThreadId,
        request: RequestId,
        scroll: usize,
    },
    Output {
        request: OutputRequest,
        body: OutputBody,
        scroll: u16,
    },
    Picker(Picker),
    Help {
        scroll: u16,
    },
    /// What a task offers: its details, its chat and its threads.
    Task {
        card: CardId,
        selected: usize,
    },
    /// A task's or a thread's details.
    Details {
        target: Target,
        scroll: u16,
    },
}

/// What a picker lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum List {
    /// Sessions and bots to switch to, and projects to start a session in.
    #[default]
    Sessions,
    Model,
    Contacts,
    /// The command palette: every action.
    Commands,
    /// The thread's changed files, to open in a tool that takes `{file}`.
    Files(ToolKind),
}

/// The picker's query and the selected row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picker {
    pub query: String,
    pub selected: usize,
    /// What the picker lists.
    pub list: List,
    pub filter: crate::center::Filter,
    pub by_state: bool,
}

/// A composer's text and cursor, a byte offset on a char boundary, with
/// its undo history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// The explicit model, if any, for a session's first message.
    pub selection: Option<String>,
    pub text: String,
    pub cursor: usize,
    pub undo: Vec<(String, usize)>,
    pub redo: Vec<(String, usize)>,
    /// The column `j` and `k` keep across shorter lines, as vim's
    /// curswant. `usize::MAX` after `$` means the end of each line.
    pub column: Option<usize>,
}

/// What `y`, `d` and `c` last took, for `p` to put back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    /// Whole lines, which paste on their own lines.
    pub lines: bool,
}

/// Which draft the composer edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DraftKey {
    Thread(ThreadId),
    New(String),
}

/// The terminal the TUI runs in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    /// Any terminal: tools take over the screen, threads open here.
    #[default]
    Plain,
    /// Rex: tools open in splits and threads in new tabs.
    Rex,
}

/// The vim input state: a count being typed, a pending prefix key, and an
/// operator waiting for its motion with the count typed before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vim {
    pub count: Option<u32>,
    pub pending: Option<char>,
    pub operator: Option<(crate::action::Operator, u32)>,
}

#[derive(Clone, Debug)]
pub struct Model {
    /// The project of the directory the TUI started in, offered first
    /// for a new session.
    pub home: String,
    pub screen: Screen,
    pub(crate) tabs: Vec<ThreadId>,
    pub focus: Focus,
    pub overlay: Option<Overlay>,
    /// Lines scrolled up from the end of the transcript. 0 follows it.
    pub scroll: u16,
    pub(crate) output_attempt: u64,
    /// Show available command and tool text in full for this conversation.
    pub(crate) expanded_output: Option<ThreadId>,
    /// The selected decision or task in the task pane, decisions first.
    pub side_selected: usize,
    /// How many decisions the pane listed last, so the selection can
    /// follow its task when decisions come and go.
    pub seen_decisions: Option<usize>,
    /// Tasks whose thread tree is folded away.
    pub folded: HashSet<CardId>,
    /// The frame of the working tasks' spinners.
    pub spin: u8,
    /// The task pane is toggled away from its default for the width:
    /// hidden when wide, open over the main pane when narrow.
    pub side_toggled: bool,
    pub drafts: HashMap<DraftKey, Draft>,
    /// Retain the draft while awaiting the result, even if the operator
    /// switches projects. Pending prompts can never be sent a second time.
    pub(crate) pending_starts: HashMap<String, Draft>,
    pub vim: Vim,
    /// The pane prefix was pressed: the next key is looked up among the
    /// pane keys.
    pub panes: bool,
    pub(crate) command_scope: Option<crate::commands::Scope>,
    pub(crate) slash: Option<crate::commands::Slash>,
    pub register: Register,
    pub look: Look,
    /// The commands `[tools]` names.
    pub tools: Tools,
    /// The terminal the TUI runs in.
    pub host: Host,
    /// The active botd alias, independent of the terminal type.
    pub host_name: Option<String>,
    /// Names from botd's hosts, without any route or credential data.
    pub known_hosts: Vec<String>,
    pub(crate) directory: crate::contacts::Directory,
    pub(crate) center_targets: Option<crate::center::Targets>,
    /// Last highlighted destination, scoped to its authenticated connection.
    pub(crate) seen_session: Option<(Status, crate::view::Pick)>,
    pub(crate) seen_contacts: Vec<Option<crate::contacts::Target>>,
    /// What the runtime found at each thread folder it looked at.
    pub folders: HashMap<String, Folder>,
    pub size: (u16, u16),
    /// The open request last seen, so a new one can take focus once.
    pub seen_request: Option<RequestId>,
    /// Keep a submitted approval locked across navigation and reconnects.
    pub(crate) decisions: HashMap<(ThreadId, DecisionId), Submission>,
    pub(crate) submissions: HashMap<(ThreadId, RequestId), Submission>,
    /// The agent's question the composer answers, chosen in the task
    /// pane. The next message sent on its thread is the answer.
    pub answering: Option<DecisionId>,
    /// The last failure, shown until the next key.
    pub notice: Option<String>,
    pub(crate) notification: Option<String>,
    pub quit: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Submission {
    Sending,
    Unknown,
}

impl Model {
    pub(crate) fn visible_notice(&self, data: &Data) -> Option<&String> {
        self.notice.as_ref().or_else(|| {
            self.notification
                .as_ref()
                .filter(|_| data.receives_notices())
        })
    }

    pub(crate) fn output_expanded(&self) -> bool {
        self.expanded_output.is_some() && self.expanded_output == self.thread()
    }

    /// The model at startup: the picker open over an empty screen.
    pub fn new(home: String, size: (u16, u16)) -> Self {
        Self {
            home,
            screen: Screen::Empty,
            tabs: Vec::new(),
            focus: Focus::Transcript,
            overlay: Some(Overlay::Picker(Picker::default())),
            scroll: 0,
            output_attempt: 0,
            expanded_output: None,
            side_selected: 0,
            seen_decisions: None,
            answering: None,
            folded: HashSet::new(),
            spin: 0,
            side_toggled: false,
            drafts: HashMap::new(),
            pending_starts: HashMap::new(),
            vim: Vim::default(),
            panes: false,
            slash: None,
            command_scope: None,
            register: Register::default(),
            look: Look::default(),
            tools: Tools::default(),
            folders: HashMap::new(),
            host: Host::Plain,
            host_name: None,
            known_hosts: Vec::new(),
            directory: crate::contacts::Directory::default(),
            center_targets: None,
            seen_session: None,
            seen_contacts: Vec::new(),
            size,
            seen_request: None,
            decisions: HashMap::new(),
            submissions: HashMap::new(),
            notice: None,
            notification: None,
            quit: false,
        }
    }

    pub(crate) fn in_contacts(&self) -> bool {
        matches!(&self.overlay, Some(Overlay::Picker(p)) if p.list == List::Contacts)
    }

    pub fn thread(&self) -> Option<ThreadId> {
        match self.screen {
            Screen::Thread(id) => Some(id),
            _ => None,
        }
    }

    pub fn draft_key(&self) -> Option<DraftKey> {
        match &self.screen {
            Screen::Empty => None,
            Screen::Draft { root } if self.pending_starts.contains_key(root) => None,
            Screen::Draft { root } => Some(DraftKey::New(root.clone())),
            Screen::Thread(id) => Some(DraftKey::Thread(*id)),
        }
    }

    pub fn draft(&self) -> Option<&Draft> {
        self.draft_key().and_then(|k| self.drafts.get(&k))
    }
}

/// What the runtime feeds the update function.
#[derive(Clone, Debug)]
pub enum Event {
    Output(OutputRequest, OutputBody),
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste(String),
    Resize(u16, u16),
    /// The terminal gained (`true`) or lost focus.
    Focus(bool),
    /// The server told this front end about something.
    Notified(botd_client::protocol::Notification),
    /// A mirror or the connection status changed.
    Changed,
    /// The next spinner frame is due. The runtime sends it only while a
    /// task on screen is working.
    Tick,
    /// The session the runtime created for a draft.
    Started {
        root: String,
        thread: ThreadId,
    },
    /// A command failed; the text says what and why.
    Failed(String),
    StartFailed {
        root: String,
        reason: String,
    },
    DecisionFailed {
        thread: ThreadId,
        decision: DecisionId,
        unknown: bool,
        reason: String,
    },
    AnswerFailed {
        thread: ThreadId,
        request: RequestId,
        unknown: bool,
        reason: String,
    },
    ContactLost {
        decision: Option<DecisionId>,
        request: Option<RequestId>,
        thread: ThreadId,
        reason: String,
        text: Option<String>,
    },
    /// The server may have committed a message. Never put it back into a draft.
    MessageUnconfirmed {
        starting: Option<String>,
    },
    /// A message to `thread` was not sent: `text` goes back to its
    /// composer, and `reason` says why.
    Unsent {
        thread: ThreadId,
        text: String,
        reason: String,
    },
}

/// What the update function asks the runtime to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    FetchOutput(OutputRequest),
    Send {
        thread: ThreadId,
        command: Command,
    },
    /// Registers the project if the server lacks it, creates a session in
    /// it and sends it `prompt`, then reports [`Event::Started`].
    Start {
        root: String,
        selection: Option<String>,
        title: String,
        prompt: String,
    },
    /// Hands the terminal, or a Rex split, to an external tool.
    Tool(Launch),
    /// Runs this command in a new Rex tab.
    NewTab(Vec<String>),
    /// Opens a separate viewer next to the invoking Rex block.
    Split {
        direction: crate::rex::Split,
        argv: Vec<String>,
    },
}

/// A thread command, before the runtime mints its ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Message(String),
    Answer {
        request: RequestId,
        answer: RequestAnswer,
    },
    /// Answers a decision an agent raised.
    Decide {
        decision: DecisionId,
        answer: DecisionAnswer,
    },
    Interrupt(TurnId),
}

/// What the server holds, as the client mirrors it, borrowed for one
/// update or one frame.
#[derive(Clone, Copy)]
pub struct Data<'a> {
    pub shell: &'a View<ShellMirror>,
    /// The view of the thread on screen, once its subscription is open.
    pub thread: Option<&'a View<ThreadMirror>>,
    pub status: &'a Status,
}

impl<'a> Data<'a> {
    pub fn shell(&self) -> Option<&'a botd_client::protocol::ShellSnapshot> {
        self.live_shell()
    }

    /// Management and navigation actions must not use a cached snapshot.
    pub(crate) fn live_shell(&self) -> Option<&'a botd_client::protocol::ShellSnapshot> {
        if self.shell.sync == botd_client::SyncState::Live
            && matches!(
                self.status,
                Status::Connected {
                    role: botd_client::protocol::Role::Operator
                        | botd_client::protocol::Role::Observer,
                    ..
                }
            )
        {
            self.shell.mirror.as_ref().map(|m| &m.shell)
        } else {
            None
        }
    }

    pub(crate) fn receives_notices(&self) -> bool {
        self.live_shell().is_some() && crate::contacts::operator(self.status)
    }

    /// The thread's mirror, if it is the one on screen.
    pub fn mirror(&self, model: &Model) -> Option<&'a ThreadMirror> {
        self.live_shell()?;
        let id = model.thread()?;
        self.thread
            .filter(|v| v.sync == botd_client::SyncState::Live)
            .and_then(|v| v.mirror.as_ref())
            .filter(|m| m.stream.id() == id)
    }
}
