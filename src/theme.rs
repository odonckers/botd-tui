//! The styles the TUI draws with, by what they mean. Every color is one of
//! the terminal's sixteen named colors, so the user's terminal theme
//! decides how each looks, light or dark.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;

/// Terminal capabilities, independent of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub ascii: bool,
    pub color: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            ascii: false,
            color: true,
        }
    }
}

impl Look {
    pub fn from_env() -> Self {
        let color = std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty());
        let ascii = !color
            || matches!(std::env::var("TERM").as_deref(), Ok("dumb" | "cons25"))
            || matches!(locale.as_deref(), Some("C" | "POSIX"));
        Self { ascii, color }
    }

    pub fn input(self) -> Style {
        if self.color {
            Style::new().bg(Color::Black).fg(Color::White)
        } else {
            Style::new()
        }
    }

    pub const fn border_set(self) -> border::Set<'static> {
        if self.ascii {
            border::Set {
                top_left: "+",
                top_right: "+",
                bottom_left: "+",
                bottom_right: "+",
                vertical_left: "|",
                vertical_right: "|",
                horizontal_top: "-",
                horizontal_bottom: "-",
            }
        } else {
            border::PLAIN
        }
    }
}

/// Takes every color out of a drawn frame, keeping text attributes.
pub fn strip_colors(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        cell.fg = Color::Reset;
        cell.bg = Color::Reset;
    }
}

pub fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

pub fn reversed() -> Style {
    Style::new().add_modifier(Modifier::REVERSED)
}

/// What has focus, and the marks that belong to botd.
pub const ACCENT: Color = Color::Cyan;

pub fn accent() -> Style {
    Style::new().fg(ACCENT)
}

/// The border of a pane without focus.
pub fn quiet_border() -> Style {
    Style::new().fg(Color::DarkGray)
}

pub fn focused_border() -> Style {
    Style::new().fg(ACCENT)
}

/// What the user wrote.
pub fn user() -> Style {
    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

pub fn ok() -> Style {
    Style::new().fg(Color::Green)
}

pub fn working() -> Style {
    Style::new().fg(Color::Yellow)
}

pub fn error() -> Style {
    Style::new().fg(Color::Red)
}

/// Something that waits on the user.
pub fn attention() -> Style {
    Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD)
}

/// A tool, a command or a plan: what the agent does, not what it says.
pub fn tool() -> Style {
    Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD)
}

/// A two-cell gutter independent of the status glyph. The line style
/// covers trailing cells too, without measuring or padding Unicode labels.
pub fn list_row(
    mut line: ratatui::text::Line<'static>,
    selected: bool,
    marker: &'static str,
    focused: bool,
) -> ratatui::text::Line<'static> {
    let style = if selected && focused {
        chosen()
    } else {
        bold()
    };
    line.spans
        .insert(0, ratatui::text::Span::styled(marker, style));
    if selected {
        line.style = Style::new()
            .bg(Color::Black)
            .fg(Color::White)
            .patch(line.style);
    }
    line
}

/// Accent for the focused pane or action.
pub fn chosen() -> Style {
    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
}

/// Selected text, and the selected row of the picker.
pub fn selection() -> Style {
    Style::new()
        .fg(Color::Magenta)
        .add_modifier(Modifier::REVERSED)
}

/// The label of an editing mode or a key layer, as vim's status line shows
/// it, and the color that names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Insert,
    Normal,
    Visual,
    VisualLine,
    Pending,
    Pane,
}

impl Badge {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Insert => " INSERT ",
            Self::Normal => " NORMAL ",
            Self::Visual => " VISUAL ",
            Self::VisualLine => " V-LINE ",
            Self::Pending => " PENDING ",
            Self::Pane => " ^X PANES ",
        }
    }

    pub fn fit(self, width: u16) -> Option<ratatui::text::Span<'static>> {
        let label = self.label();
        (crate::view::text_width(label) <= width)
            .then(|| ratatui::text::Span::styled(label, self.style()))
    }

    pub fn style(self) -> Style {
        let color = match self {
            Self::Insert => Color::Green,
            Self::Normal | Self::Pending => Color::Blue,
            Self::Visual | Self::VisualLine => Color::Magenta,
            Self::Pane => Color::Yellow,
        };
        Style::new()
            .fg(color)
            .add_modifier(Modifier::REVERSED | Modifier::BOLD)
    }
}
