//! The ratatui terminal user interface.
//!
//! One model ([`Model`]), one update function ([`update()`]) that does no
//! I/O, and views ([`render`]) that draw the model and the client's
//! mirrors. [`run`] is the small runtime around them: it owns the
//! terminal, feeds events in, performs the effects that come out, and
//! keeps exactly the thread on screen subscribed.

mod action;
mod approval;
mod avatar;
mod center;
pub mod cli;
mod commands;
pub mod config;
mod contacts;
mod edit;
mod leader;
mod model;
mod notify;
mod output;
mod review;
mod rex;
mod runtime;
mod side;
mod tabs;
mod tasks;
mod theme;
mod tools;
mod transcript;
mod update;
mod view;
mod vim;

pub use action::{ACTIONS, Action, Context, Keys, Motion, Operator, key_label};
pub use model::{
    Command, Data, Draft, DraftKey, Effect, Event, Focus, Host, List, Mode, Model, Overlay, Picker,
    Register, Screen,
};
pub use notify::Notices;
pub use output::{OutputBody, OutputRequest};
pub use rex::{Split, Wanted, wanted};
pub use runtime::{Setup, run, run_on};
pub use runtime::{Workspace, run_named};
pub use tasks::{CardId, Target};
pub use theme::Look;
pub use tools::{Folder, Launch, ToolKind, Tools};
pub use update::{title_from, update};
pub use view::render;
