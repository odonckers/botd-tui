//! Linux PTY check with an executable that exits without opening a socket.
//! Pass a real daemon to `cold_start.py` separately to exercise the happy path.

#[cfg(target_os = "linux")]
#[test]
fn failed_cold_start_is_bounded_and_only_spawns_once() {
    let status = std::process::Command::new("python3")
        .args(["tests/cold_start.py", env!("CARGO_BIN_EXE_botui")])
        .status()
        .expect("python3 for the Linux PTY test");
    assert!(status.success());
}
