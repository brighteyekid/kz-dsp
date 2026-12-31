//! A second daemon must not take the control socket from the running one.

use std::{fs, os::unix::net::UnixListener, process::Command};

#[test]
fn second_daemon_refuses_to_start() {
    let dir = std::env::temp_dir().join(format!("iem-single-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("iem-dspd.sock");
    let _running = UnixListener::bind(&socket).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_iem-dspd"))
        .env("XDG_RUNTIME_DIR", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .status()
        .unwrap();

    assert!(!status.success());
    assert!(socket.exists());
    assert!(!dir.join("iem-dspd").exists(), "must not touch the config");
    fs::remove_dir_all(&dir).unwrap();
}
