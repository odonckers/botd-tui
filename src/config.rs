//! botui's own settings, in `$XDG_CONFIG_HOME/botui/config.toml`. Which
//! daemon to reach is botd's `[hosts]`, read through botd-config; how the
//! TUI looks and what it runs beside it are botui's alone.

use std::path::{Path, PathBuf};

use botd_client::domain::NotifiedEvent;
use serde::Deserialize;

/// The whole file. A key botui does not know is an error, so a typo is
/// never silently ignored.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub tui: Tui,
    pub tools: Tools,
    pub notifications: Notifications,
}

/// `[tui]`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Tui {
    /// The split v0.2.0 daemon serves without a subcommand.
    pub legacy_autostart: bool,
    /// `auto` uses Rex when `REX_BLOCK` is set; `off` never does.
    pub rex: Rex,
    // Parse old values without rewriting the file or offering alternate layouts.
    #[serde(rename = "border")]
    legacy_border: Border,
    #[serde(rename = "panes")]
    legacy_panes: Panes,
    pub avatars: Avatars,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Avatars {
    Text,
    #[default]
    Still,
    Animate,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rex {
    #[default]
    Auto,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Border {
    #[default]
    Rounded,
    Plain,
    Thick,
    Double,
    None,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Panes {
    Relaxed,
    #[default]
    Boxed,
    Compact,
}

/// `[tools]`: the command line run for each kind of tool, in the folder of
/// the thread on screen. A tool that is not set has no action.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Tools {
    pub diff: Option<String>,
    pub git: Option<String>,
    pub markdown: Option<String>,
    pub files: Option<String>,
    pub browser: Option<String>,
}

/// `[notifications]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    pub events: Vec<NotifiedEvent>,
    pub bell: bool,
    pub desktop: bool,
    pub skip_when_visible: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            events: vec![
                NotifiedEvent::Decision,
                NotifiedEvent::TaskFinished,
                NotifiedEvent::TaskFailed,
            ],
            bell: true,
            desktop: false,
            skip_when_visible: true,
        }
    }
}

impl Config {
    /// Where the file lives: `$XDG_CONFIG_HOME/botui/config.toml`, or
    /// `~/.config/botui/config.toml`.
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(base.join("botui").join("config.toml"))
    }

    /// The file at `path`, or the defaults when there is none.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_is_the_defaults() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn every_table_reads() {
        let config = Config::parse(
            r#"
            [tui]
            rex = "off"
            border = "none"
            panes = "compact"
            [tools]
            git = "lazygit"
            [notifications]
            events = ["turn_failed"]
            desktop = true
            "#,
        )
        .unwrap();
        assert_eq!(config.tui.rex, Rex::Off);
        assert_eq!(config.tui.legacy_border, Border::None);
        assert_eq!(config.tui.legacy_panes, Panes::Compact);
        assert_eq!(config.tools.git.as_deref(), Some("lazygit"));
        assert_eq!(config.notifications.events, vec![NotifiedEvent::TurnFailed]);
        assert!(config.notifications.desktop && config.notifications.bell);
    }

    #[test]
    fn a_misspelled_key_is_an_error() {
        assert!(Config::parse("[tui]\nborders = \"none\"").is_err());
        assert!(Config::parse("[hosts.nas]").is_err());
    }

    #[test]
    fn every_legacy_appearance_pair_still_parses() {
        for border in ["rounded", "plain", "thick", "double", "none"] {
            for panes in ["relaxed", "boxed", "compact"] {
                let text = format!("[tui]\nborder='{border}'\npanes='{panes}'");
                let settings = Config::parse(&text).unwrap();
                assert_eq!(
                    crate::Setup::from_config(&settings).look,
                    crate::Setup::from_config(&Config::default()).look
                );
            }
        }
    }
}
