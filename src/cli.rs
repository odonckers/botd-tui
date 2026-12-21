//! The `botui` command line, kept apart from `main` so the manual page
//! test reads the same definition the binary parses.

use clap::{Args, Parser, Subcommand};

/// The terminal client for botd. With no command, it opens on the
/// default bot's standing thread, or with the Command Center open when there is
/// no default bot.
#[derive(Parser, Debug)]
#[command(name = "botui", version)]
pub struct Cli {
    /// The `[hosts]` entry in botd's configuration to connect to, in
    /// place of the default host.
    #[arg(long, global = true, value_name = "NAME")]
    pub host: Option<String>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Open the TUI on one bot, session or thread.
    Attach(Attach),
}

#[derive(Args, Debug)]
pub struct Attach {
    /// Open the bot's standing thread. Use bot@server for an exact contact on the selected host.
    #[arg(conflicts_with_all = ["session", "thread"], required_unless_present_any = ["session", "thread"])]
    pub bot: Option<String>,
    /// The session to open: its id, or a unique prefix of it.
    #[arg(long, value_name = "ID", conflicts_with = "thread")]
    pub session: Option<String>,
    /// The thread to open: its id, or a unique prefix of it.
    #[arg(long, value_name = "ID")]
    pub thread: Option<String>,
}
