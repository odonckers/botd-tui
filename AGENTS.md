# botd-tui

Follow [odonckers/conventions](https://github.com/odonckers/conventions) for the rules every odonckers repository shares. This file adds only this project's own.

`botui` is a terminal front end for [botd](https://github.com/odonckers/botd), and an example of building one on botd's Rust client package, `botd-client`. Its place among the botd repositories is in botd's README, under Repositories.

## Rules

- botd only through `botd-client` and the wire protocol. No reading botd's files, database or state, and no running `botd` except as the autostart command botd-client takes. botd's configuration is read for `[hosts]` alone. If botui needs something the protocol lacks, it goes into botd's spec first.
- botui's own settings live in `$XDG_CONFIG_HOME/botui/config.toml` (`src/config.rs`). Every key is documented in `README.md`, and an unknown key is an error.
- The TUI has no colors of its own. It draws with the terminal's sixteen named colors.
- The TUI is focused: one bot or session in the main pane, its tasks on the right, and a picker that floats over the middle to switch. No sidebar on the left. It keeps a context options bar, `?` for keys, mouse and tap everywhere, and is usable at phone width. Navigation uses vim motions.
- Rex is the first-class terminal. Every other terminal must work with standard sequences.
- One model, one update function that does no I/O, and views that draw the model. Effects run in `src/runtime.rs` only.

## Commands

- `cargo test`: unit tests, the UI tests in `tests/ui.rs` and the manual page check.
- `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`.
- The manual pages in `man/man1/` are generated from `src/cli.rs`; rewrite them with `BOTUI_BLESS=1 cargo test --test man` after changing a command, an option or its doc comment.
