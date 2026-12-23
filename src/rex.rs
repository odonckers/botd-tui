//! What the TUI tells its terminal: the tab's name and status under Rex,
//! and the command that brings the tab back after a restart. This module
//! works out what to say from the model; the runtime says it, through the
//! `rex` executable and two escape sequences (OSC 7501 program status and
//! OSC 7577 program resume). No Rex code is linked.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use botd_client::domain::{DecisionKind, RequestDetails, ThreadId};
use botd_client::protocol::{ShellSnapshot, ThreadStatus};

use crate::model::{Data, Model};
use crate::side::{self, Queued};
use std::fmt::Write as _;

/// The `app` every status record carries.
const APP: &str = "botui";
/// The longest `title` and `msg` OSC 7501 takes, decoded.
const TITLE_MAX: usize = 192;
const MSG_MAX: usize = 2048;

/// What the terminal should know about the screen right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// The tab's name: the bot or session on screen.
    pub tab: Option<String>,
    /// The command that opens this screen again.
    pub resume: Option<Vec<String>>,
    /// OSC 7501 report bodies: the thread on screen, then one child per
    /// item of the decision queue.
    pub status: Vec<String>,
}

/// What the terminal should know for the model and mirror as they are.
pub fn wanted(model: &Model, data: &Data) -> Wanted {
    let Some(shell) = data.shell() else {
        return Wanted::default();
    };
    let Some(id) = model.thread() else {
        return Wanted::default();
    };
    let bot = shell.bots.iter().find(|b| b.standing_thread == Some(id));
    let thread = shell.thread(id);
    let tab = bot
        .map(|b| b.name.clone())
        .or_else(|| thread.map(|t| t.title.clone()));
    let resume = model
        .directory
        .opened
        .is_none()
        .then(|| attach(model, shell, id));
    let mut status = Vec::new();
    if let Some(thread) = thread {
        status.push(report(
            &root_state(shell, id, thread.status),
            None,
            tab.as_deref(),
            None,
        ));
    }
    for queued in side::queue(Some(shell)) {
        let (id, kind) = match queued {
            Queued::Request(d) => (
                d.request.to_string(),
                match d.details {
                    RequestDetails::Approval { .. } => Some("permission"),
                    RequestDetails::Question { .. } => Some("question"),
                },
            ),
            Queued::Agent(d) => (
                d.decision.to_string(),
                match d.kind {
                    DecisionKind::Question => Some("question"),
                    DecisionKind::Approval { .. } => Some("permission"),
                    DecisionKind::Attention { .. } => None,
                },
            ),
        };
        let mut state = "state=blocked".to_owned();
        if let Some(kind) = kind {
            state.push_str(":kind=");
            state.push_str(kind);
        }
        let title = shell.thread(queued.thread()).map(|t| t.title.as_str());
        status.push(report(
            &state,
            Some(&format!("decision/{}", id.replace('-', ""))),
            title,
            Some(&queued.label(shell)),
        ));
    }
    Wanted {
        tab,
        resume,
        status,
    }
}

/// Thread identity survives a bot rename and cannot follow a reused bot name.
pub fn attach(model: &Model, shell: &ShellSnapshot, id: ThreadId) -> Vec<String> {
    let mut args = vec!["botui".into()];
    if let Some(alias) = &model.host_name {
        args.push(format!("--host={alias}"));
    }
    // Opening a plain session in another pane must not opt a paired
    // operator into task administration.
    let selector = if shell.thread(id).is_some_and(|t| t.bot.is_some())
        || shell.bots.iter().any(|b| b.standing_thread == Some(id))
    {
        "--thread"
    } else {
        "--session"
    };
    args.extend(["attach".into(), selector.into(), id.to_string()]);
    args
}

/// Placement relative to the viewer that invoked the action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// Vertical divider.
    Right,
    /// Horizontal divider.
    Below,
}

/// A full block ID also identifies its containing session. Explicit targeting
/// prevents a focus change while the CLI starts from moving the split.
pub(crate) struct Block {
    id: String,
    pane: bool,
}

impl Block {
    pub(crate) fn parse(id: String, pane: bool) -> Option<Self> {
        let raw = id.strip_prefix("block:")?;
        let uuid = uuid::Uuid::try_parse(raw).ok()?;
        (uuid.hyphenated().to_string() == raw).then_some(Self { id, pane })
    }

    pub(crate) fn rename(&self, title: &str) -> Vec<String> {
        let mut args = if self.pane {
            vec!["block".into(), "rename".into(), self.id.clone()]
        } else {
            vec!["window".into(), "rename".into()]
        };
        let label = line(title, TITLE_MAX);
        args.push(if label.is_empty() {
            APP.to_owned()
        } else if label.starts_with('-') {
            format!("{APP} {label}")
        } else {
            label
        });
        args
    }

    fn split(&self, direction: Split) -> Vec<String> {
        vec![
            "split".into(),
            "--block".into(),
            self.id.clone(),
            match direction {
                Split::Right => "--split=right".into(),
                Split::Below => "--split=below".into(),
            },
        ]
    }

    pub(crate) fn viewer(&self, direction: Option<Split>, command: Vec<String>) -> Vec<String> {
        let mut args = match direction {
            Some(direction) => {
                let mut split = self.split(direction);
                // Rex saves this nonsecret flag with the terminal. A child
                // labels its block without renaming the whole parent tab.
                split.extend(["--env".into(), "BOTUI_REX_PANE=1".into()]);
                split
            }
            None => vec!["run".into(), "--session".into(), self.id.clone()],
        };
        args.push("--".into());
        args.extend(command);
        args
    }

    pub(crate) fn tool(&self, launch: crate::Launch) -> Vec<String> {
        let mut args = self.split(Split::Right);
        args.extend([
            "--cwd".into(),
            launch.folder,
            "--".into(),
            "sh".into(),
            "-c".into(),
            launch.command,
        ]);
        args
    }
}

fn root_state(shell: &ShellSnapshot, id: ThreadId, status: ThreadStatus) -> String {
    match status {
        ThreadStatus::Running => "state=working".to_owned(),
        ThreadStatus::Waiting => {
            let kind = side::queue(Some(shell))
                .into_iter()
                .find(|q| q.thread() == id)
                .and_then(|q| match q {
                    Queued::Request(d) => Some(match d.details {
                        RequestDetails::Approval { .. } => "permission",
                        RequestDetails::Question { .. } => "question",
                    }),
                    Queued::Agent(d) => match d.kind {
                        DecisionKind::Question => Some("question"),
                        DecisionKind::Approval { .. } => Some("permission"),
                        DecisionKind::Attention { .. } => None,
                    },
                });
            kind.map_or_else(
                || "state=blocked".to_owned(),
                |kind| format!("state=blocked:kind={kind}"),
            )
        }
        ThreadStatus::Idle | ThreadStatus::Unknown => "state=idle".to_owned(),
    }
}

/// One OSC 7501 report body.
fn report(state: &str, id: Option<&str>, title: Option<&str>, msg: Option<&str>) -> String {
    let mut body = state.to_owned();
    if let Some(id) = id {
        body.push_str(":id=");
        body.push_str(id);
    }
    body.push_str(":app=");
    body.push_str(APP);
    if let Some(title) = title.map(|t| line(t, TITLE_MAX)).filter(|t| !t.is_empty()) {
        body.push_str(":title=");
        body.push_str(&STANDARD.encode(title));
    }
    if let Some(msg) = msg.map(|m| line(m, MSG_MAX)).filter(|m| !m.is_empty()) {
        body.push_str(":msg=");
        body.push_str(&STANDARD.encode(msg));
    }
    body
}

/// `text` as one line without control characters, cut to `max` bytes on a
/// character boundary.
fn line(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

/// The body of an OSC 7577 resume report for `argv`, signed with `token`.
pub fn resume_report(pid: u32, time: u64, argv: Option<&[String]>, token: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let mut body = format!("pid={pid}:time={time}");
    match argv {
        Some(argv) => {
            body.push_str(":argv=");
            let words: Vec<String> = argv.iter().map(|w| STANDARD.encode(w)).collect();
            body.push_str(&words.join(","));
        }
        None => body.push_str(":clear=1"),
    }
    let mac = Sha256::digest(format!("{body}:{token}"));
    let hex = mac.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    });
    format!("{body}:mac={hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "block:01a10d99-0c06-7795-bf67-798ce4c36a33";

    #[test]
    fn an_explicit_block_anchors_the_new_pane_and_its_label() {
        for invalid in ["", "0", "editor", "block:xyz", "--host=other", "block:6a33"] {
            assert!(Block::parse(invalid.into(), false).is_none());
        }
        let tab = Block::parse(BLOCK.into(), false).unwrap();
        let pane = Block::parse(BLOCK.into(), true).unwrap();
        assert_eq!(tab.rename("chief"), ["window", "rename", "chief"]);
        assert_eq!(
            pane.rename("code\nreview"),
            ["block", "rename", BLOCK, "code review"]
        );
        assert_eq!(
            pane.rename("--help"),
            ["block", "rename", BLOCK, "botui --help"]
        );
        assert_eq!(
            pane.viewer(None, vec!["botui".into()]),
            ["run", "--session", BLOCK, "--", "botui"]
        );
        for (direction, flag) in [
            (Split::Right, "--split=right"),
            (Split::Below, "--split=below"),
        ] {
            let words = vec![
                "botui".into(),
                "--host=nas".into(),
                "attach".into(),
                "--thread".into(),
                "id".into(),
            ];
            assert_eq!(
                tab.viewer(Some(direction), words),
                [
                    "split",
                    "--block",
                    BLOCK,
                    flag,
                    "--env",
                    "BOTUI_REX_PANE=1",
                    "--",
                    "botui",
                    "--host=nas",
                    "attach",
                    "--thread",
                    "id",
                ]
            );
        }
        assert_eq!(
            tab.tool(crate::Launch {
                folder: "/work/demo repo".into(),
                command: "git diff".into()
            }),
            [
                "split",
                "--block",
                BLOCK,
                "--split=right",
                "--cwd",
                "/work/demo repo",
                "--",
                "sh",
                "-c",
                "git diff"
            ]
        );
    }

    #[test]
    fn the_resume_report_matches_the_specifications_example() {
        // The Program Resume Protocol's overview example, signed with the
        // token its `mac` section uses.
        let argv = [
            "nvim",
            "-S",
            "/home/user/.local/state/nvim/sessions/8f2c1d.vim",
        ]
        .map(str::to_owned);
        assert_eq!(
            resume_report(74877, 1_795_543_200, Some(&argv), "dummy-token-replace-me"),
            "pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b"
        );
    }

    #[test]
    fn a_status_line_has_no_control_characters_and_fits() {
        assert_eq!(line("a\nb\tc", 10), "a b c");
        assert_eq!(line("ééé", 5), "éé");
    }
}
