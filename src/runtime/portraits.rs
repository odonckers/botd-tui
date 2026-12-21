//! The single active picture is owned by this alternate screen. Always
//! clean up before giving the terminal back, including during unwinding.
use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::time::Instant;

use crate::avatar::{self, Slot};

static ACTIVE: AtomicU32 = AtomicU32::new(0);

pub(super) fn clear() {
    let number = ACTIVE.swap(0, Ordering::SeqCst);
    if number != 0 {
        super::write_out(&avatar::remove(number));
    }
}

// Do not guess from truecolor or keyboard support. A graphics query would
// compete with crossterm for replies, so restrict this to a direct Kitty
// session. No multiplexer passthrough or remote terminals.
fn supported(tty: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    tty && env("TERM").as_deref() == Some("xterm-kitty")
        && ["KITTY_WINDOW_ID", "KITTY_PID"]
            .iter()
            .all(|k| env(k).is_some_and(|v| v.parse::<u32>().is_ok_and(|v| v > 0)))
        && [
            "TMUX",
            "STY",
            "ZELLIJ",
            "ZELLIJ_SESSION_NAME",
            "REX_BLOCK",
            "SSH_TTY",
            "SSH_CONNECTION",
        ]
        .iter()
        .all(|k| env(k).is_none())
}

#[derive(Default)]
pub(super) struct Pictures {
    pub enabled: bool,
    motion: bool,
    shown: Option<Slot>,
    closed: bool,
    wake: Option<Instant>,
}

impl Pictures {
    pub fn detect(color: bool) -> Self {
        if !cfg!(all(debug_assertions, botui_contact_fixture)) {
            return Self::default();
        }
        let mode = std::env::var("BOTUI_FIXTURE_MODE").unwrap_or_default();
        let enabled = mode != "text"
            && std::env::var_os("REDUCE_MOTION").is_none()
            && color
            && supported(
                io::stdin().is_terminal() && io::stdout().is_terminal(),
                |k| std::env::var_os(k).map(|v| v.to_string_lossy().into_owned()),
            );
        Self {
            enabled,
            motion: enabled && mode == "animate",
            ..Self::default()
        }
    }

    /// A blink costs two redraws every few seconds, even when otherwise idle.
    /// Repeated key events must neither retransmit nor defer it.
    fn changed(&mut self, slot: Option<Slot>, focused: bool, now: Instant) -> bool {
        let moving = self.motion && focused && slot.is_some();
        let changed = self.shown != slot;
        let closed = moving
            && !changed
            && self
                .wake
                .is_some_and(|t| if now >= t { !self.closed } else { self.closed });
        if changed || self.closed != closed || moving != self.wake.is_some() {
            self.wake = moving.then(|| {
                now + if closed {
                    Duration::from_millis(160)
                } else {
                    Duration::from_secs(3)
                }
            });
        }
        let redraw = changed || self.closed != closed;
        self.shown = slot;
        self.closed = closed;
        redraw
    }

    pub async fn next_frame(&self) {
        match self.wake {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending().await,
        }
    }

    pub fn sync(&mut self, slot: Option<Slot>, focused: bool) {
        if !self.enabled {
            return;
        }
        if ACTIVE.load(Ordering::SeqCst) == 0 {
            self.shown = None;
        }
        if !self.changed(slot, focused, Instant::now()) {
            return;
        }
        clear();
        if let Some(slot) = slot {
            let bytes = super::new_id().to_bytes_le();
            let number = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]).max(1);
            ACTIVE.store(number, Ordering::SeqCst);
            super::write_out(&avatar::place(slot, number, self.closed));
        }
    }

    pub fn invalidate(&mut self) {
        self.shown = None;
        self.wake = None;
        clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use botd_client::domain::{BotId, ThreadId};
    use ratatui::layout::Position;

    fn slot(x: u16) -> Slot {
        Slot {
            bot: BotId::from_u128(42),
            icon: avatar::Icon::Orbit,
            thread: ThreadId::from_u128(123),
            at: Position::new(x, 2),
        }
    }

    #[test]
    fn only_direct_kitty_is_eligible() {
        let kitty = |key: &str| match key {
            "TERM" => Some("xterm-kitty".to_owned()),
            "KITTY_PID" | "KITTY_WINDOW_ID" => Some("123".to_owned()),
            _ => None,
        };
        assert!(supported(true, kitty));
        assert!(!supported(false, kitty));
        for key in ["TERM", "KITTY_PID", "KITTY_WINDOW_ID"] {
            assert!(!supported(true, |k| if k == key { None } else { kitty(k) }));
        }
        for key in [
            "TMUX",
            "STY",
            "ZELLIJ",
            "REX_BLOCK",
            "SSH_TTY",
            "SSH_CONNECTION",
            "TERM",
            "KITTY_PID",
        ] {
            assert!(!supported(true, |k| if k == key {
                Some("other".into())
            } else {
                kitty(k)
            }));
        }
    }

    #[test]
    fn stills_have_no_timer_and_moving_or_losing_a_slot_retires_it_once() {
        let mut state = Pictures::default();
        let now = Instant::now();
        assert!(state.changed(Some(slot(2)), true, now));
        assert!(!state.changed(Some(slot(2)), true, now + Duration::from_secs(5)));
        assert!(state.wake.is_none());
        assert!(state.changed(Some(slot(8)), true, now));
        assert!(state.changed(None, true, now));
        assert!(!state.changed(None, true, now));
    }

    #[test]
    fn a_blink_does_not_follow_focus_or_a_switch_to_another_bot() {
        let mut state = Pictures {
            motion: true,
            ..Pictures::default()
        };
        let now = Instant::now();
        let first = Some(slot(2));
        assert!(state.changed(first, true, now));
        let blink = state.wake.unwrap();
        assert!(!state.changed(first, true, now + Duration::from_secs(1)));
        assert!(state.changed(first, true, blink));
        assert!(state.closed);
        assert!(state.changed(first, false, blink));
        assert!(!state.closed && state.wake.is_none());
        assert!(!state.changed(first, true, blink));
        assert!(state.changed(first, true, state.wake.unwrap()));
        assert!(state.closed);
        let changed_icon = Slot {
            icon: avatar::Icon::Bounce,
            ..slot(2)
        };
        assert!(state.changed(Some(changed_icon), true, blink));
        assert!(!state.closed);
        let next = Slot {
            bot: BotId::from_u128(44),
            ..slot(2)
        };
        assert!(state.changed(Some(next), true, blink));
        assert!(!state.closed);
    }
}
