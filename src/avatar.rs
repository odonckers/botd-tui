//! One decorative two-cell portrait. Identity always remains in the text.
//! `BotSummary` has no artwork field yet. This is the only asset selection
//! point, private to the UI. No paths, encoded media or terminal input.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use botd_client::domain::{BotId, ThreadId};
use botd_client::protocol::ContactAvatar;
use ratatui::layout::Position;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    pub bot: BotId,
    pub icon: Icon,
    pub thread: ThreadId,
    pub at: Position,
}

/// A fixed-size frame also bounds direct transmission to one Kitty packet.
type Pixels = [u8; 16 * 16 * 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Orbit,
    Blink,
    Bounce,
}

impl Icon {
    pub fn select(entry: &crate::contacts::Entry, graphics: bool) -> Option<Self> {
        if !graphics {
            return None;
        }
        match entry.avatar? {
            ContactAvatar::Orbit => Some(Self::Orbit),
            ContactAvatar::Blink => Some(Self::Blink),
            ContactAvatar::Bounce => Some(Self::Bounce),
            ContactAvatar::Unknown => None,
        }
    }
}

fn portrait(icon: Icon, alternate: bool) -> Pixels {
    let mut pixels = [0; 1024];
    let mut rect = |x: usize, y: usize, w: usize, h: usize, gray: u8| {
        for row in y..y + h {
            for col in x..x + w {
                let i = (row * 16 + col) * 4;
                pixels[i..i + 4].copy_from_slice(&[gray, gray, gray, 255]);
            }
        }
    };
    match icon {
        Icon::Orbit => {
            rect(6, 5, 4, 6, 195);
            rect(5, 6, 6, 4, 230);
            for (x, y) in [
                (1, 8),
                (3, 4),
                (7, 2),
                (11, 4),
                (13, 8),
                (11, 12),
                (7, 14),
                (3, 12),
            ] {
                rect(x, y, 1, 1, 160);
            }
            rect(if alternate { 12 } else { 0 }, 7, 3, 3, 255);
        }
        Icon::Blink => {
            rect(1, 3, 14, 10, 60);
            for x in [4, 10] {
                let y = if alternate { 9 } else { 5 };
                rect(x, y, 2, 10 - y, 255);
            }
        }
        Icon::Bounce => {
            let y = if alternate { 1 } else { 6 };
            rect(5, y, 6, 8, 190);
            rect(4, y + 1, 8, 6, 220);
            rect(6, y + 2, 2, 2, 255);
            rect(3, 15, 10, 1, 140);
        }
    }
    pixels
}

/// Two single-column characters only, even for a Unicode or malformed name.
pub(crate) fn initials(name: &str) -> String {
    let mut letters = name.chars().take(64).filter(char::is_ascii_alphanumeric);
    let first = letters.next().unwrap_or('?');
    let second = letters.next().unwrap_or('.');
    format!(
        "{}{}",
        first.to_ascii_uppercase(),
        second.to_ascii_uppercase()
    )
}

/// Kitty graphics protocol, direct RGBA only. Allocate by image number (I)
/// so a pre-existing image ID cannot be overwritten. C=1 leaves the cursor
/// in place, q=2 prevents responses entering the keyboard input stream.
pub(crate) fn place(slot: Slot, number: u32, blink: bool) -> String {
    packet(slot.at, number, &portrait(slot.icon, blink))
}

// The encoder accepts only one fully decoded tile of the right size.
fn packet(at: Position, number: u32, pixels: &Pixels) -> String {
    let body = STANDARD.encode(pixels);
    let row = u32::from(at.y) + 1;
    let col = u32::from(at.x) + 1;
    format!(
        "\x1b7\x1b[{row};{col}H\x1b_Ga=T,t=d,f=32,s=16,v=16,c=2,r=1,C=1,q=2,I={number};{body}\x1b\\\x1b8"
    )
}

/// Delete only the newest image with our number, including its data.
pub(crate) fn remove(number: u32) -> String {
    format!("\x1b_Ga=d,d=N,I={number},q=2\x1b\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_are_two_safe_columns() {
        assert_eq!(initials("chief"), "CH");
        assert_eq!(initials("✿"), "?.");
        assert_eq!(initials("x"), "X.");
        assert_eq!(initials("\x1b_G\x1b\\\n\u{202e}c"), "GC");
    }

    #[test]
    fn only_exact_rgba_tiles_can_reach_one_quiet_direct_packet() {
        // Synthetic decoded frames. Even a payload containing a terminal
        // terminator cannot become control data.
        let mut fixture = vec![0; 1024];
        fixture[..6].copy_from_slice(b"\x1b\\\x1b_Ga");
        let at = Position::new(4, 7);
        let frame = <&Pixels>::try_from(fixture.as_slice()).unwrap();
        let data = packet(at, 73, frame);
        let payload = data
            .strip_prefix("\x1b7\x1b[8;5H\x1b_Ga=T,t=d,f=32,s=16,v=16,c=2,r=1,C=1,q=2,I=73;")
            .unwrap()
            .strip_suffix("\x1b\\\x1b8")
            .unwrap();
        assert!(payload.len() <= 4096);
        assert_eq!(STANDARD.decode(payload).unwrap(), fixture);
        assert!(<&Pixels>::try_from(&fixture[..1023]).is_err());
        fixture.push(0);
        assert!(<&Pixels>::try_from(fixture.as_slice()).is_err());
        assert_eq!(remove(73), "\x1b_Ga=d,d=N,I=73,q=2\x1b\\");
    }

    #[test]
    fn shared_directory_examples_select_only_authorized_builtins() {
        for case in crate::contacts::fixture::cases() {
            let got = match case.response.entries.first() {
                None => "unavailable",
                Some(entry) => match Icon::select(entry, !case.reduced_motion) {
                    Some(Icon::Orbit) => "orbit",
                    Some(Icon::Blink) => "blink",
                    Some(Icon::Bounce) => "bounce",
                    None => "initials",
                },
            };
            assert_eq!(got, case.expected_without_poster, "{}", case.case);
        }
        for icon in [Icon::Orbit, Icon::Blink, Icon::Bounce] {
            assert_ne!(portrait(icon, false), portrait(icon, true));
        }
    }
}
