//! The runtime: the terminal, the event loop and the effects.

mod directory;
mod input;
mod portraits;
#[cfg(test)]
mod resume_tests;

use std::fmt::Write as _;
use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use botd_client::domain::{
    ItemId, ProjectCommand, ProjectId, ThreadCommand, ThreadId, TurnId, UserMessage,
};
use botd_client::protocol::{CommandOutcome, ProjectSummary, ShellSnapshot};
use botd_client::{
    Client, CommandError, ShellMirror, Status, Subscription, SyncState, ThreadMirror, command_id,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    supports_keyboard_enhancement,
};
use tokio::sync::mpsc;

use crate::model::{Command, Data, Effect, Event, Model};
use crate::theme::Look;
use crate::tools::{Folder, Launch, Tools};

/// How often a working task's spinner turns.
const SPIN: Duration = Duration::from_millis(100);

/// Whether the terminal took the keyboard protocol that reports
/// shift-enter, so it is undone on the way out.
static ENHANCED_KEYS: AtomicBool = AtomicBool::new(false);

/// What the TUI reads from the configuration at start.
#[derive(Clone, Debug)]
pub struct Setup {
    pub look: Look,
    pub avatars: crate::config::Avatars,
    pub tools: Tools,
    /// Use Rex where it is found (`tui.rex = "auto"`).
    pub rex: bool,
    pub notices: crate::notify::Notices,
}

impl Setup {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            avatars: config.tui.avatars,
            look: Look::from_env(),
            tools: Tools::from_config(&config.tools),
            rex: config.tui.rex == crate::config::Rex::Auto,
            notices: crate::notify::Notices::from_config(&config.notifications),
        }
    }
}

/// Runs the TUI on `client` until the user quits. `home` is the project
/// folder offered first for a new session.
pub async fn run(client: Client, home: String, setup: Setup) -> io::Result<()> {
    run_on(client, home, None, setup).await
}

/// Runs the TUI with `thread` on screen, or with the picker open when
/// there is none.
pub async fn run_on(
    client: Client,
    home: String,
    thread: Option<ThreadId>,
    setup: Setup,
) -> io::Result<()> {
    run_named(client, home, thread, setup, None, Vec::new(), None).await
}

/// Keep the initial inventory and its updates on the same connection and
/// subscription. The contact picker always makes its own directory calls.
pub struct Workspace {
    client: Client,
    shell: Subscription<ShellMirror>,
}

impl From<Client> for Workspace {
    fn from(client: Client) -> Self {
        let shell = client.subscribe_shell();
        Self { client, shell }
    }
}

impl Workspace {
    /// An explicit operator thread lookup may need bot-owned task records.
    /// Normal sessions, contacts and observers keep the general shell.
    pub fn for_command(client: Client, command: Option<&crate::cli::Command>) -> Self {
        if manages_threads(client.role(), command) {
            let shell = client.subscribe_management();
            Self { client, shell }
        } else {
            client.into()
        }
    }

    /// The shell, once its first snapshot arrived.
    pub async fn initial_inventory(&mut self) -> Result<ShellSnapshot, String> {
        let shell = &mut self.shell;
        let view = tokio::time::timeout(
            Duration::from_secs(20),
            shell.wait_for(|v| v.sync == SyncState::Live || matches!(v.sync, SyncState::Failed(_))),
        )
        .await
        .map_err(|_| "the server sent no shell snapshot".to_owned())?
        .map_err(|_| "the connection closed".to_owned())?;
        match (&view.sync, &view.mirror) {
            (SyncState::Failed(_), _) => Err("shell unavailable".into()),
            (_, Some(mirror)) => Ok(mirror.shell.clone()),
            (_, None) => Err("the server sent no shell snapshot".to_owned()),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
}

fn manages_threads(
    role: botd_client::protocol::Role,
    command: Option<&crate::cli::Command>,
) -> bool {
    role == botd_client::protocol::Role::Operator
        && matches!(command, Some(crate::cli::Command::Attach(attach)) if attach.thread.is_some())
}

/// As `run_on`, with display names from the caller's existing host selection.
/// Only the supplied client is used. Other configured hosts are never probed.
pub async fn run_named(
    workspace: impl Into<Workspace>,
    home: String,
    thread: Option<ThreadId>,
    setup: Setup,
    host_name: Option<String>,
    known_hosts: Vec<String>,
    requested: Option<String>,
) -> io::Result<()> {
    let workspace = workspace.into();
    let client = &workspace.client;
    let mut status = client.status();
    if !matches!(
        *status.borrow_and_update(),
        Status::Connected {
            role: botd_client::protocol::Role::Operator | botd_client::protocol::Role::Observer,
            ..
        }
    ) {
        return Err(io::Error::other("no active reader connection"));
    }
    let initial = if let Some(name) = requested {
        let live = tokio::time::timeout(Duration::from_secs(20), directory::initial(client, name))
            .await
            .map_err(|_| io::Error::other("contact lookup timed out"))?
            .map_err(io::Error::other)?;
        if status.has_changed().unwrap_or(true) {
            return Err(io::Error::other("connection changed"));
        }
        Some(live)
    } else {
        None
    };
    let terminal = Screen::enter()?;
    let mut followed: Option<(ThreadId, Subscription<ThreadMirror>)> = None;
    let size = terminal.0.size()?;
    let mut model = Model::new(home, (size.width, size.height));
    (model.host_name, model.known_hosts) = (host_name, known_hosts);
    model.look = setup.look;
    model.tools = setup.tools.clone();
    let terminal_link = Link::detect(setup.rex);
    if terminal_link.rex.is_some() {
        model.host = crate::model::Host::Rex;
    }
    if let Some(thread) = thread {
        model.screen = crate::Screen::Thread(thread);
        model.overlay = None;
    }
    if let Some((opened, sub)) = initial {
        model.screen = crate::Screen::Thread(opened.thread);
        model.overlay = None;
        followed = Some((opened.thread, sub));
        model.directory.opened = Some(opened);
    }
    if status.has_changed().unwrap_or(true) {
        return Err(io::Error::other("connection changed during startup"));
    }
    interact(
        workspace,
        setup,
        model,
        terminal_link,
        terminal,
        followed,
        status,
    )
    .await
}

async fn thread_changed(followed: &mut Option<(ThreadId, Subscription<ThreadMirror>)>) -> bool {
    match followed {
        Some((_, subscription)) => subscription.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

fn spinner() -> tokio::time::Interval {
    let mut spin = tokio::time::interval(SPIN);
    spin.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    spin
}

async fn interact(
    workspace: Workspace,
    setup: Setup,
    mut model: Model,
    mut terminal_link: Link,
    mut terminal: Screen,
    mut followed: Option<(ThreadId, Subscription<ThreadMirror>)>,
    mut status: tokio::sync::watch::Receiver<botd_client::Status>,
) -> io::Result<()> {
    let Workspace { client, mut shell } = workspace;
    let authority = status.borrow().clone();
    let mut connection = authority.clone();
    let mut picker = directory::Picker::default();
    let mut pictures = portraits::Pictures::detect(setup.look.color, setup.avatars);
    let (events, mut inbox) = mpsc::unbounded_channel();
    let mut keys = input::Input::start(&status);
    forward_notices(&client, setup.notices.clone(), events.clone());

    let mut spin = spinner();
    let mut presence = Presence::start(&client, &model, setup.notices.skip_when_visible);
    let mut hangup = signal(tokio::signal::unix::SignalKind::hangup())?;
    let mut terminate = signal(tokio::signal::unix::SignalKind::terminate())?;

    loop {
        // Only the thread on screen is subscribed.
        if followed.as_ref().map(|(id, _)| *id) != model.thread() {
            followed = model.thread().map(|id| (id, client.subscribe_thread(id)));
        }
        let spinning = {
            let shell_view = shell.view();
            let thread_view = followed.as_ref().map(|(_, s)| s.view());
            let data = Data {
                shell: &shell_view,
                thread: thread_view.as_deref(),
                status: &connection,
            };
            terminal_link.check(&authority, &status.borrow(), &data, &mut io::stdout())?;
            terminal.draw(&mut model, &data, &mut pictures, presence.focused)?;
            keys.drawn(&model, &data, &status);
            terminal_link.sync(&model, &data, &mut io::stdout());
            crate::view::animating(&model, &data)
        };
        picker.sync(&client, &model, &connection);
        let mut changed_connection = false;
        let event = tokio::select! {
            reply = picker.next() => {
                if !status.has_changed().unwrap_or(true) {
                    picker.accept(&mut model, &mut followed, reply);
                }
                Some(Event::Changed)
            }
            event = keys.next(&model) => event,
            event = inbox.recv() => event,
            changed = shell.changed() => changed.ok().map(|()| Event::Changed),
            changed = thread_changed(&mut followed) => changed.then_some(Event::Changed),
            changed = status.changed() => {
                changed_connection = true;
                changed.ok().map(|()| Event::Changed)
            },
            () = pictures.next_frame() => continue,
            _ = spin.tick(), if spinning => Some(Event::Tick),
            _ = hangup.recv() => None,
            _ = terminate.recv() => None,
        };
        let Some(event) = event else { break };
        changed_connection |= status.has_changed().unwrap_or(true);
        let latest = status.borrow_and_update().clone();
        if changed_connection || latest != connection {
            if matches!(model.overlay, Some(crate::Overlay::Approval { .. })) {
                model.overlay = None;
            }
            picker.reset(&mut model);
        }
        if matches!(event, Event::Resize(..)) || latest != connection {
            pictures.invalidate();
        }
        connection = latest;
        let (effects, projects, input) = {
            let shell_view = shell.view();
            let thread_view = followed.as_ref().map(|(_, s)| s.view());
            let data = Data {
                shell: &shell_view,
                thread: thread_view.as_deref(),
                status: &connection,
            };
            terminal_link.check(&authority, &connection, &data, &mut io::stdout())?;
            let event = keys.validate(event, changed_connection, &model, &data, &setup.notices);
            let input = presence.hears(&event);
            let effects = crate::update::step(&mut model, event, &data);
            let projects = data.shell().map(|s| s.projects.clone()).unwrap_or_default();
            (effects, projects, input)
        };
        if input || presence.viewing != presence.wanted_viewing(&model) {
            presence.tell(&client, &model);
        }
        let dispatch = Dispatch {
            client: &client,
            events: &events,
            projects: &projects,
            opened: model.directory.opened.as_ref(),
            connection: &status,
        };
        apply(effects, &mut terminal, &mut terminal_link, dispatch).await;
        if model.quit {
            // The person quit: nothing to bring back after a restart.
            terminal_link.resume(None, &mut io::stdout());
            break;
        }
    }
    Ok(())
}

struct Dispatch<'a> {
    client: &'a Client,
    events: &'a mpsc::UnboundedSender<Event>,
    projects: &'a [ProjectSummary],
    opened: Option<&'a crate::contacts::Opened>,
    connection: &'a tokio::sync::watch::Receiver<Status>,
}

/// Carries out what the update asked for.
async fn apply(
    effects: Vec<Effect>,
    terminal: &mut Screen,
    terminal_link: &mut Link,
    dispatch: Dispatch<'_>,
) {
    let events = dispatch.events;
    for effect in effects {
        match (effect, &terminal_link.rex) {
            (Effect::Tool(launch), Some(block)) => {
                run_rex(block.tool(launch), events.clone());
            }
            (Effect::Tool(launch), None) => {
                if let Err(reason) = hand_over(terminal, launch).await {
                    let _ = events.send(Event::Failed(reason));
                }
                // Leaving the screen cleared the status, and the tool
                // may have replaced the resume record: say both again.
                terminal_link.forget();
            }
            (Effect::NewTab(argv), Some(block)) => {
                run_rex(block.viewer(None, argv), events.clone());
            }
            (Effect::Split { direction, argv }, Some(block)) => {
                run_rex(block.viewer(Some(direction), argv), events.clone());
            }
            (effect, _) => perform(effect, &dispatch),
        }
    }
}

/// The terminal's tab, status and resume record, kept in step with the
/// screen. Rex features need Rex; the resume record needs only a terminal
/// that gave this process an `OSC7577_TOKEN`.
struct Link {
    rex: Option<crate::rex::Block>,
    token: Option<String>,
    sent: crate::rex::Wanted,
}

impl Link {
    fn detect(allowed: bool) -> Self {
        let rex = allowed
            .then(|| std::env::var("REX_BLOCK").ok())
            .flatten()
            .and_then(|id| {
                crate::rex::Block::parse(id, std::env::var("BOTUI_REX_PANE").as_deref() == Ok("1"))
            });
        Self::new(rex, allowed.then(|| std::env::var(TOKEN).ok()).flatten())
    }

    fn new(rex: Option<crate::rex::Block>, token: Option<String>) -> Self {
        let token = token.filter(|t| {
            (22..=64).contains(&t.len())
                && t.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        });
        Self {
            rex,
            token,
            sent: crate::rex::Wanted::default(),
        }
    }

    // Stop before drawing or handling queued replies under a different authority.
    fn check(
        &mut self,
        authority: &Status,
        current: &Status,
        data: &Data,
        out: &mut impl io::Write,
    ) -> io::Result<()> {
        let changed = matches!(current, Status::Connected { .. }) && current != authority;
        let refused = matches!(data.shell.sync, SyncState::Failed(_))
            || data
                .thread
                .is_some_and(|v| matches!(v.sync, SyncState::Failed(_)));
        if changed || refused {
            self.resume(None, out);
            if let Some(block) = &self.rex
                && self.sent.tab.is_some()
            {
                run_rex(block.rename("botui"), None);
            }
            return Err(io::Error::other(
                "connection identity changed or access refused, reopen botui",
            ));
        }
        Ok(())
    }

    /// Tells the terminal what changed since the last call.
    fn sync(&mut self, model: &Model, data: &Data, out: &mut impl io::Write) {
        let wanted = crate::rex::wanted(model, data);
        // A missing mirror is temporary. A directory conversation or unsent
        // draft deliberately has no safe command to restore.
        if wanted.resume.is_some()
            || model.directory.opened.is_some()
            || matches!(model.screen, crate::Screen::Draft { .. })
        {
            self.resume(wanted.resume, out);
        }
        if let Some(block) = &self.rex
            && wanted.tab != self.sent.tab
        {
            run_rex(block.rename(wanted.tab.as_deref().unwrap_or("botui")), None);
        }
        if self.rex.is_some() && wanted.status != self.sent.status {
            let mut out = String::from("\x1b]7501;state=clear\x1b\\");
            for body in &wanted.status {
                let _ = write!(out, "\x1b]7501;{body}\x1b\\");
            }
            write_out(&out);
            STATUS_SET.store(!wanted.status.is_empty(), Ordering::SeqCst);
        }
        self.sent.tab = wanted.tab;
        self.sent.status = wanted.status;
    }

    // OSC 7577 clears only the reporting process's record. Never clear on
    // hangup, termination or terminal loss. Only remember flushed reports.
    fn resume(&mut self, next: Option<Vec<String>>, out: &mut impl io::Write) {
        let Some(token) = &self.token else { return };
        if self.sent.resume == next {
            return;
        }
        let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
            return;
        };
        let body =
            crate::rex::resume_report(std::process::id(), now.as_secs(), next.as_deref(), token);
        if out
            .write_all(format!("\x1b]7577;{body}\x1b\\").as_bytes())
            .and_then(|()| out.flush())
            .is_ok()
        {
            self.sent.resume = next;
        }
    }

    fn forget(&mut self) {
        self.sent.resume = None;
        self.sent.status = Vec::new();
    }
}

/// Whether the person is using the TUI, as the server last heard it.
struct Presence {
    focused: bool,
    /// The thread named as on screen.
    viewing: Option<ThreadId>,
    skip_when_visible: bool,
}

impl Presence {
    /// The person just started `bot`, so it starts focused.
    fn start(client: &Client, model: &Model, skip_when_visible: bool) -> Self {
        let mut presence = Self {
            focused: true,
            viewing: None,
            skip_when_visible,
        };
        presence.tell(client, model);
        presence
    }

    /// Notes what `event` says about focus. Returns whether to tell the
    /// server: on a change of focus, and on input, which keeps a focus from
    /// going idle.
    fn hears(&mut self, event: &Event) -> bool {
        match event {
            Event::Focus(focused) => {
                self.focused = *focused;
                true
            }
            Event::Key(_) | Event::Mouse(_) | Event::Paste(_) => {
                self.focused = true;
                true
            }
            _ => false,
        }
    }

    fn wanted_viewing(&self, model: &Model) -> Option<ThreadId> {
        if self.skip_when_visible {
            model.thread()
        } else {
            None
        }
    }

    /// Tells the server. The client drops repeats and holds a focus to one
    /// report a second.
    fn tell(&mut self, client: &Client, model: &Model) {
        self.viewing = self.wanted_viewing(model);
        let presence = if self.focused {
            botd_client::protocol::Presence::Focused
        } else {
            botd_client::protocol::Presence::Background
        };
        client.report_presence(presence, self.viewing);
    }
}

/// Passes on the notifications `[notifications]` asks for.
fn forward_notices(
    client: &Client,
    notices: crate::notify::Notices,
    events: mpsc::UnboundedSender<Event>,
) {
    let mut pushed = client.notifications();
    tokio::spawn(async move {
        loop {
            match pushed.recv().await {
                Ok(notice) if notices.wants(&notice) => {
                    if events.send(Event::Notified(notice)).is_err() {
                        return;
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

/// Rings the bell and shows a desktop notification, as `[notifications]`
/// says.
fn show(notices: &crate::notify::Notices, notification: &botd_client::protocol::Notification) {
    if notices.bell {
        write_out("\x07");
    }
    if notices.desktop
        && let Some(argv) = crate::notify::desktop(notification)
    {
        tokio::task::spawn_blocking(move || {
            let _ = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .env_remove(TOKEN)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
    }
}

/// The variable a terminal sets for the Program Resume Protocol.
const TOKEN: &str = "OSC7577_TOKEN";

/// A status record was set, so leaving clears it.
static STATUS_SET: AtomicBool = AtomicBool::new(false);

/// Writes escape sequences between frames.
fn write_out(text: &str) {
    use std::io::Write as _;
    let mut out = io::stdout();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// Runs `rex` with `args` in the background, reporting a failure as a
/// notice when `events` is given.
fn run_rex(args: Vec<String>, events: impl Into<Option<mpsc::UnboundedSender<Event>>>) {
    let events = events.into();
    tokio::task::spawn_blocking(move || {
        let outcome = std::process::Command::new("rex")
            .args(&args)
            .env_remove(TOKEN)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output();
        let failure = match outcome {
            Ok(out) if out.status.success() => return,
            Ok(out) => format!(
                "`rex {}` failed: {}",
                args.first().map_or("", String::as_str),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => format!("running rex failed: {e}"),
        };
        if let Some(events) = events {
            let _ = events.send(Event::Failed(failure));
        }
    });
}

fn signal(kind: tokio::signal::unix::SignalKind) -> io::Result<tokio::signal::unix::Signal> {
    tokio::signal::unix::signal(kind)
}

/// Asks the input thread to stop reading, so a tool gets the keys.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// The input thread is not reading.
static PARKED: AtomicBool = AtomicBool::new(false);
/// How long the input thread waits for a key before it looks at
/// [`PAUSED`] again.
const INPUT_POLL: Duration = Duration::from_millis(50);

/// Reads terminal input on its own thread, which blocks, and forwards it.
/// It stops reading while a tool has the terminal.
fn read_input(
    events: mpsc::UnboundedSender<(input::Frame, Event)>,
    displayed: tokio::sync::watch::Receiver<input::Frame>,
) {
    std::thread::spawn(move || {
        loop {
            if PAUSED.load(Ordering::SeqCst) {
                PARKED.store(true, Ordering::SeqCst);
                std::thread::sleep(INPUT_POLL);
                continue;
            }
            PARKED.store(false, Ordering::SeqCst);
            match event::poll(INPUT_POLL) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => return,
            }
            let frame = displayed.borrow().clone();
            let event = match event::read() {
                Ok(event::Event::Key(key)) => Event::Key(key),
                Ok(event::Event::Mouse(mouse)) => Event::Mouse(mouse),
                Ok(event::Event::Paste(text)) => Event::Paste(text),
                Ok(event::Event::Resize(width, height)) => Event::Resize(width, height),
                Ok(event::Event::FocusGained) => Event::Focus(true),
                Ok(event::Event::FocusLost) => Event::Focus(false),
                Err(_) => return,
            };
            if events.send((frame, event)).is_err() {
                return;
            }
        }
    });
}

/// What is at `folder` on this machine.
fn look_at(folder: &str) -> Folder {
    let path = Path::new(folder);
    if !path.is_dir() {
        Folder::Absent
    } else if path.join(".git").exists() {
        Folder::Git
    } else {
        Folder::Plain
    }
}

/// Gives the whole terminal to a tool until it exits, then takes it back.
/// The terminal is restored to the TUI's modes however the tool exits.
async fn hand_over(terminal: &mut Screen, launch: Launch) -> Result<(), String> {
    PAUSED.store(true, Ordering::SeqCst);
    while !PARKED.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    restore();
    let Launch { command, folder } = launch;
    let shown = command.clone();
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .current_dir(&folder)
            .env_remove(TOKEN)
            .status()
    })
    .await;
    let entered = terminal.modes();
    PAUSED.store(false, Ordering::SeqCst);
    entered.map_err(|e| format!("taking the terminal back failed: {e}"))?;
    match status {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("`{shown}` exited with {status}")),
        Ok(Err(e)) => Err(format!("`{shown}` could not start: {e}")),
        Err(e) => Err(format!("`{shown}` failed: {e}")),
    }
}

/// The terminal in full-screen raw mode, restored when dropped and on a
/// panic.
struct Screen(Terminal<CrosstermBackend<Stdout>>);

impl Screen {
    fn draw(
        &mut self,
        model: &mut Model,
        data: &Data,
        pictures: &mut portraits::Pictures,
        focused: bool,
    ) -> io::Result<()> {
        if let Some(folder) = crate::tools::folder(model, data) {
            let found = look_at(&folder);
            model.folders.insert(folder, found);
        }
        let (mut slot, mut targets) = (None, None);
        self.0.draw(|frame| {
            (slot, targets) = crate::view::paint(frame, model, data, pictures.enabled);
        })?;
        model.center_targets = targets;
        pictures.sync(slot, focused);
        Ok(())
    }

    fn enter() -> io::Result<Self> {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        let mut screen = Self(Terminal::new(CrosstermBackend::new(io::stdout()))?);
        screen.modes()?;
        Ok(screen)
    }

    /// Puts the terminal in the TUI's modes and has the next frame draw
    /// every cell, as at start and after a tool gives the terminal back.
    fn modes(&mut self) -> io::Result<()> {
        if let Err(e) = Self::enter_modes() {
            restore();
            return Err(e);
        }
        self.0.clear()
    }

    fn enter_modes() -> io::Result<()> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen)?;
        // Optional: without them keys still reach every action.
        let _ = execute!(io::stdout(), EnableMouseCapture);
        let _ = execute!(io::stdout(), EnableBracketedPaste);
        // Focus events tell the server when the person looks away.
        let _ = execute!(io::stdout(), EnableFocusChange);
        // Shift-enter reaches the TUI only through the keyboard protocol
        // kitty, Ghostty, WezTerm, foot and Rex share. Without it, alt-enter
        // and ^j still start a new line.
        if supports_keyboard_enhancement().unwrap_or(false)
            && execute!(
                io::stdout(),
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )
            .is_ok()
        {
            ENHANCED_KEYS.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore();
        let _ = self.0.show_cursor();
    }
}

fn restore() {
    portraits::clear();
    if STATUS_SET.swap(false, Ordering::SeqCst) {
        write_out("\x1b]7501;state=clear\x1b\\");
    }
    if ENHANCED_KEYS.swap(false, Ordering::SeqCst) {
        let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture,
        LeaveAlternateScreen,
        ratatui::crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
}

fn new_id() -> uuid::Uuid {
    uuid::Uuid::now_v7()
}

fn wire_command(command: Command) -> (&'static str, ThreadCommand) {
    match command {
        Command::Message(text) => (
            "sending the message",
            ThreadCommand::SendMessage {
                turn: TurnId::from_uuid(new_id()),
                item: ItemId::from_uuid(new_id()),
                message: UserMessage {
                    text,
                    attachments: Vec::new(),
                },
            },
        ),
        Command::Answer { request, answer } => (
            "answering",
            ThreadCommand::AnswerRequest { request, answer },
        ),
        Command::Decide { decision, answer } => (
            "answering",
            ThreadCommand::AnswerDecision { decision, answer },
        ),
        Command::Interrupt(turn) => ("interrupting", ThreadCommand::Interrupt { turn }),
    }
}

fn send_command(dispatch: &Dispatch, thread: ThreadId, command: Command) {
    let client = dispatch.client.clone();
    let events = dispatch.events.clone();
    let connection = dispatch.connection.clone();

    let opened = dispatch.opened.cloned();
    tokio::spawn(async move {
        let decision = match &command {
            Command::Decide { decision, .. } => Some(*decision),
            _ => None,
        };
        let request = match &command {
            Command::Answer { request, .. } => Some(*request),
            _ => None,
        };
        let unsent = match &command {
            Command::Message(text) => Some(text.clone()),
            _ => None,
        };
        if let Some(opened) = opened
            && let Err(reason) = directory::verify(&client, &opened, thread).await
        {
            let _ = events.send(Event::ContactLost {
                decision,
                request,
                thread,
                reason: reason.to_owned(),
                text: unsent,
            });
            return;
        }
        if connection.has_changed().unwrap_or(true) {
            let _ = events.send(Event::ContactLost {
                decision,
                request,
                thread,
                reason: "connection changed before sending".into(),
                text: unsent,
            });
            return;
        }
        let (what, command) = wire_command(command);
        let outcome = client.thread_command(thread, command_id(), command).await;
        let unknown = matches!(outcome, Err(CommandError::OutcomeUnknown));
        if let Err(reason) = accepted(what, outcome) {
            let event = match unsent {
                Some(_) if unknown => Event::MessageUnconfirmed { starting: None },
                Some(text) => Event::Unsent {
                    thread,
                    text,
                    reason,
                },
                None if let Some(decision) = decision => Event::DecisionFailed {
                    thread,
                    decision,
                    unknown,
                    reason,
                },
                None if let Some(request) = request => Event::AnswerFailed {
                    thread,
                    request,
                    unknown,
                    reason,
                },
                None => Event::Failed(reason),
            };
            let _ = events.send(event);
        }
    });
}

/// Performs one effect in the background, reporting back as an event.
fn perform(effect: Effect, dispatch: &Dispatch) {
    let client = dispatch.client.clone();
    let events = dispatch.events.clone();
    let mut connection = dispatch.connection.clone();
    match effect {
        Effect::FetchOutput(request) => {
            tokio::spawn(async move {
                if connection.has_changed().unwrap_or(true) {
                    return;
                }
                let read = client.item_output(request.thread, request.item);
                let body = match tokio::time::timeout(Duration::from_secs(30), read).await {
                    Ok(reply) => crate::OutputBody::received(reply),
                    Err(_) => crate::OutputBody::Failed("Output request timed out"),
                };
                let _ = events.send(Event::Output(request, body));
            });
        }
        Effect::Send { thread, command } => send_command(dispatch, thread, command),
        Effect::Start {
            root,
            selection,
            title,
            prompt,
        } => {
            let projects = dispatch.projects.to_vec();
            tokio::spawn(async move {
                let started = tokio::select! {
                    biased;
                    _ = connection.changed() => Ok(None),
                    result = start(&client, &root, title, prompt, &projects, selection) => result,
                };
                let event = match started {
                    Ok(Some(thread)) => Event::Started { root, thread },
                    Ok(None) => Event::MessageUnconfirmed {
                        starting: Some(root),
                    },
                    Err(reason) => Event::StartFailed { root, reason },
                };
                let _ = events.send(event);
            });
        }
        // The event loop hands the terminal over itself.
        Effect::Tool(_) | Effect::NewTab(_) | Effect::Split { .. } => {}
    }
}

fn accepted(what: &str, outcome: Result<CommandOutcome, CommandError>) -> Result<(), String> {
    match outcome {
        Ok(CommandOutcome::Accepted { .. }) => Ok(()),
        Ok(CommandOutcome::Rejected { rejection }) => {
            Err(format!("{what} was refused: {rejection}"))
        }
        Err(e) => Err(format!("{what} failed: {e}")),
    }
}

/// Registers the project if the server lacks it, creates the session and
/// sends its first message, as `bot new` does.
async fn start(
    client: &Client,
    root: &str,
    title: String,
    prompt: String,
    projects: &[ProjectSummary],
    selection: Option<String>,
) -> Result<Option<ThreadId>, String> {
    // Asked each time: the defaults are live configuration.
    let root = resolve(root)?;
    let root_text = root.to_string_lossy().into_owned();
    // The folder's settings may pick the profile, so ask for the project's.
    let server = client
        .describe_server_for(Some(botd_client::domain::ProjectSelector::Path {
            path: root_text.clone(),
        }))
        .await
        .map_err(|e| format!("asking the server for its defaults failed: {e}"))?;
    let (profile, model) = if let Some(choice) = selection {
        if client.role() != botd_client::protocol::Role::Operator {
            return Err("Changing the model requires an operator".into());
        }
        choice
            .parse::<botd_client::SessionModel>()?
            .resolve(&server)?
    } else {
        let profile = server
            .defaults
            .profile
            .ok_or("the server has no profile to run a session on")?;
        (profile, server.defaults.model)
    };
    let project = if let Some(known) = projects.iter().find(|p| Path::new(&p.root) == root) {
        known.id
    } else {
        let id = ProjectId::from_uuid(new_id());
        let create = ProjectCommand::Create {
            title: root
                .file_name()
                .map_or_else(|| root_text.clone(), |n| n.to_string_lossy().into_owned()),
            root: root_text,
        };
        accepted(
            "registering the project",
            client.project_command(id, command_id(), create).await,
        )?;
        id
    };
    let thread = ThreadId::from_uuid(new_id());
    let create = ThreadCommand::Create {
        spec: botd_client::domain::ThreadSpec {
            project,
            title,
            profile,
            model,
            permission_mode: server.defaults.permission_mode,
            tools: botd_client::domain::Tools::all(),
            origin: botd_client::domain::ThreadOrigin::Session,
            ask_before: Vec::new(),
            opened_by: None,
        },
    };
    accepted(
        "starting the session",
        client.thread_command(thread, command_id(), create).await,
    )?;
    let send = ThreadCommand::SendMessage {
        turn: TurnId::from_uuid(new_id()),
        item: ItemId::from_uuid(new_id()),
        message: UserMessage {
            text: prompt,
            attachments: Vec::new(),
        },
    };
    let outcome = client.thread_command(thread, command_id(), send).await;
    if matches!(outcome, Err(CommandError::OutcomeUnknown)) {
        return Ok(None);
    }
    accepted("sending the first message", outcome)?;
    Ok(Some(thread))
}

/// The folder a typed path names, with `~` for the home folder.
fn resolve(root: &str) -> Result<PathBuf, String> {
    let path = match root.strip_prefix('~') {
        Some(rest) => {
            let home = std::env::var_os("HOME").ok_or("HOME is not set, so ~ means nothing")?;
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        None => PathBuf::from(root),
    };
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if path.is_dir() {
        Ok(path)
    } else {
        Err(format!("{} is not a folder", path.display()))
    }
}
