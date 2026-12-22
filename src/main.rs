//! `botui`: connects to botd through botd-client and runs the TUI.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use botd_client::domain::ThreadId;
use botd_client::protocol::{ShellSnapshot, ThreadSummary};
use botd_client::{AutoStart, Client, ConnectOptions, Host, LOCAL, Route, SyncState};
use botd_config::{Dir, XdgPaths};
use botd_tui::cli::{Attach, Cli, Command};
use botd_tui::{Setup, config};
use clap::Parser;

/// How long botui waits for the server's first snapshot.
const PATIENCE: Duration = Duration::from_secs(20);

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("botui: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err("botui needs a terminal; script botd with `botd` itself".to_owned());
    }
    let own = config::Config::path().ok_or("neither XDG_CONFIG_HOME nor HOME is set")?;
    let settings = config::Config::load(&own)?;
    let setup = Setup::from_config(&settings);
    let paths = XdgPaths::from_env().map_err(|e| e.to_string())?;
    let botd = botd_config(&paths)?;
    let host = Host::pick(&botd, &paths, cli.host.as_deref()).map_err(|e| e.to_string())?;
    let directory = (host.name.clone(), botd.hosts.keys().cloned().collect());
    let remote = host.name != LOCAL;
    let options = options(&paths, host, settings.tui.legacy_autostart);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("starting the async runtime: {e}"))?
        .block_on(async move {
            let client = Client::connect(options).await.map_err(|e| e.to_string())?;
            let mut connection = client.status();
            let authority = connection.borrow_and_update().clone();
            let shell = shell(&client).await?;
            let mut requested = None;
            let (thread, home) = match cli.command {
                Some(Command::Attach(Attach {
                    bot: Some(name), ..
                })) if remote || name.contains('@') => {
                    requested = Some(name);
                    (None, String::new())
                }
                Some(Command::Attach(attach)) => {
                    let (thread, home) = target(&shell, attach)?;
                    (Some(thread), home)
                }
                None => {
                    // On another machine this folder means nothing: the
                    // picker offers the projects that daemon knows.
                    let here = if remote {
                        String::new()
                    } else {
                        project_folder()?
                    };
                    let default = client
                        .describe_server()
                        .await
                        .map_err(|e| e.to_string())?
                        .default_bot;
                    let thread = default.and_then(|bot| standing(&shell, &bot).ok());
                    (thread.map(|(thread, _)| thread), here)
                }
            };
            if *connection.borrow_and_update() != authority {
                return Err("connection changed during startup".into());
            }
            let run = botd_tui::run_named(
                client,
                home,
                thread,
                setup,
                Some(directory.0),
                directory.1,
                requested,
            );

            run.await.map_err(|e| format!("the terminal failed: {e}"))
        })
}

/// botd's own configuration, read for `[hosts]` alone.
fn botd_config(paths: &XdgPaths) -> Result<botd_config::Config, String> {
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| k.starts_with("BOTD_"))
        .collect();
    botd_config::load(&botd_config::Sources {
        paths,
        project_root: None,
        env: &env,
        flags: &[],
    })
    .map(|effective| effective.config)
    .map_err(|e| e.to_string())
}

/// The host's routes, and how to start botd on its socket when none runs.
fn options(paths: &XdgPaths, host: Host, legacy: bool) -> ConnectOptions {
    let socket_route = host.routes.iter().any(|r| matches!(r, Route::Socket(_)));
    ConnectOptions {
        autostart: (host.autostart && socket_route)
            .then(|| autostart(paths, legacy))
            .flatten(),
        routes: host.routes,
        name: format!("botui {}", env!("CARGO_PKG_VERSION")),
    }
}

/// botd from `PATH`, which botd-client starts detached when no daemon
/// answers on the socket route, with only the directories that place
/// its socket, logging to botd's log folder.
fn autostart(paths: &XdgPaths, legacy: bool) -> Option<AutoStart> {
    Some(AutoStart {
        program: on_path("botd")?,
        // Both CLIs identify as 0.2.0. Only the split daemon serves without arguments.
        args: if legacy {
            Vec::new()
        } else {
            vec!["serve".into()]
        },
        env: [
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
        ]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| (OsString::from(k), v)))
        .collect(),
        log: Some(paths.dir(Dir::State).join("log").join("server.log")),
    })
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|program| program.is_file())
}

/// The shell, once its first snapshot arrived.
async fn shell(client: &Client) -> Result<ShellSnapshot, String> {
    let mut shell = client.subscribe_shell();
    let view = tokio::time::timeout(
        PATIENCE,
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

/// The thread `botui attach` names and the project root it opens in, so
/// what botui shows never depends on the directory it ran in.
fn target(shell: &ShellSnapshot, attach: Attach) -> Result<(ThreadId, String), String> {
    let (wanted, scope) = match (attach.bot, attach.session, attach.thread) {
        (Some(bot), _, _) => return standing(shell, &bot),
        (None, Some(session), _) => (session, Scope::Sessions),
        (None, None, Some(thread)) => (thread, Scope::Threads),
        (None, None, None) => unreachable!("clap requires one of them"),
    };
    let thread = find(shell, &wanted, scope)?;
    let home = home_of(shell, thread).ok_or_else(|| format!("{thread} has no project"))?;
    Ok((thread, home))
}

/// The bot named `name`'s standing thread and its project root.
fn standing(shell: &ShellSnapshot, name: &str) -> Result<(ThreadId, String), String> {
    let Some(bot) = shell.bots.iter().find(|b| b.name == name) else {
        let known: Vec<&str> = shell.bots.iter().map(|b| b.name.as_str()).collect();
        return Err(if known.is_empty() {
            format!("no bot is called {name}, and the server has none")
        } else {
            format!("no bot is called {name}; the bots are {}", known.join(", "))
        });
    };
    let thread = bot.standing_thread.ok_or_else(|| {
        format!("{name} has no standing thread yet; the server makes it when it starts")
    })?;
    let home =
        home_of(shell, thread).ok_or_else(|| format!("{name}'s standing thread has no project"))?;
    Ok((thread, home))
}

/// Which threads an id names first. A bot's standing thread is no session,
/// and its id may begin as a session's does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Sessions,
    Threads,
}

impl Scope {
    fn admits(self, thread: &ThreadSummary) -> bool {
        self == Self::Threads || thread.bot.is_none()
    }

    const fn noun(self) -> &'static str {
        match self {
            Self::Sessions => "session",
            Self::Threads => "thread",
        }
    }
}

fn home_of(shell: &ShellSnapshot, thread: ThreadId) -> Option<String> {
    shell
        .thread(thread)
        .and_then(|t| shell.project(t.project))
        .map(|p| p.root.clone())
}

/// The thread whose id is `wanted` or starts with it, within `scope` first
/// and among all threads when the scope holds none.
fn find(shell: &ShellSnapshot, wanted: &str, scope: Scope) -> Result<ThreadId, String> {
    let within = |scope: Scope| -> Vec<ThreadId> {
        shell
            .threads
            .iter()
            .filter(|t| scope.admits(t))
            .map(|t| t.id)
            .filter(|id| id.to_string().starts_with(wanted))
            .collect()
    };
    let mut matching = within(scope);
    if matching.is_empty() {
        matching = within(Scope::Threads);
    }
    let noun = scope.noun();
    match matching.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no {noun} has the id {wanted}")),
        _ => Err(format!(
            "{wanted} names more than one {noun}; give more of the id"
        )),
    }
}

/// The git repository around the current directory, or the directory.
fn project_folder() -> Result<String, String> {
    let here = std::env::current_dir()
        .and_then(|d| d.canonicalize())
        .map_err(|e| format!("reading the current directory: {e}"))?;
    let root = botd_config::project_root(&here).unwrap_or(here);
    Ok(root.to_string_lossy().into_owned())
}
