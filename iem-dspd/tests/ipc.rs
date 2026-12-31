use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};

use iem_common::*;
use iem_dspd::{
    ipc::run_server,
    state::{load_or_create_config, read_config, SharedState},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

/// A fresh directory for one test, removed when it ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("iem-dspd-{test}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn config(&self) -> PathBuf {
        self.0.join("config.toml")
    }
    fn socket(&self) -> PathBuf {
        self.0.join("sock")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn start(dir: &TempDir) -> (UnixStream, Arc<SharedState>) {
    let state = Arc::new(SharedState::new(DspConfig::default()));
    tokio::spawn(run_server(dir.socket(), Arc::clone(&state), dir.config()));
    loop {
        if let Ok(stream) = UnixStream::connect(dir.socket()).await {
            return (stream, state);
        }
        tokio::task::yield_now().await;
    }
}

async fn send_raw(stream: &mut UnixStream, payload: &[u8]) -> IpcResponse {
    stream
        .write_all(&(payload.len() as u32).to_le_bytes())
        .await
        .unwrap();
    stream.write_all(payload).await.unwrap();
    let mut header = [0; 4];
    stream.read_exact(&mut header).await.unwrap();
    let mut reply = vec![0; parse_frame_len(&header) as usize];
    stream.read_exact(&mut reply).await.unwrap();
    serde_json::from_slice(&reply).unwrap()
}

async fn send(stream: &mut UnixStream, cmd: &IpcCommand) -> IpcResponse {
    send_raw(stream, &serde_json::to_vec(cmd).unwrap()).await
}

#[tokio::test]
async fn bad_input_gets_an_error_and_the_connection_survives() {
    let dir = TempDir::new("bad-input");
    let (mut stream, state) = start(&dir).await;
    for payload in [
        &b""[..],
        b"not json",
        b"\xff\xfe",
        br#"{"cmd":"unknown"}"#,
        br#"{"cmd":"set_head_yaw","yaw_deg":NaN}"#,
        br#"{"cmd":"set_head_yaw","yaw_deg":"left"}"#,
        br#"{"cmd":"set_band_gain","band":99,"gain_db":1.0}"#,
        br#"{"cmd":"set_band_gain","band":-1,"gain_db":1.0}"#,
    ] {
        let reply = send_raw(&mut stream, payload).await;
        assert!(matches!(reply, IpcResponse::Error { .. }), "{reply:?}");
    }
    assert_eq!(state.snapshot(), DspConfig::default());
}

#[tokio::test]
async fn oversized_frame_closes_the_connection() {
    let dir = TempDir::new("oversized");
    let (mut stream, _) = start(&dir).await;
    stream.write_all(&u32::MAX.to_le_bytes()).await.unwrap();
    assert_eq!(stream.read(&mut [0; 4]).await.unwrap(), 0);
}

#[tokio::test]
async fn socket_is_private_to_the_user() {
    let dir = TempDir::new("private");
    let (mut stream, _) = start(&dir).await;
    send(&mut stream, &IpcCommand::GetConfig).await;
    let mode = fs::metadata(dir.socket()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[tokio::test]
async fn head_yaw_is_normalized_and_never_saved() {
    let dir = TempDir::new("yaw");
    let (mut stream, state) = start(&dir).await;
    for (yaw_deg, want) in [(45.0, 45.0), (720.0, 0.0), (270.0, -90.0)] {
        send(&mut stream, &IpcCommand::SetHeadYaw { yaw_deg }).await;
        assert_eq!(state.head_yaw(), want);
    }
    assert!(!dir.config().exists());

    // The UI sends back a whole snapshot. Its yaw is stale by then.
    let mut config = state.snapshot();
    assert_eq!(config.spatial.hrtf.head_yaw_deg, -90.0);
    config.output_gain_db = -5.0;
    state.set_head_yaw(10.0);
    let reply = send(&mut stream, &IpcCommand::SetConfig { config }).await;
    assert!(matches!(reply, IpcResponse::Ok));
    assert_eq!(state.head_yaw(), 10.0);
    let saved = read_config(&dir.config()).unwrap();
    assert_eq!(saved.output_gain_db, -5.0);
    assert_eq!(saved.spatial.hrtf.head_yaw_deg, 0.0);
}

#[tokio::test]
async fn edits_are_clamped_applied_and_saved() {
    let dir = TempDir::new("edits");
    let (mut stream, state) = start(&dir).await;
    send(
        &mut stream,
        &IpcCommand::SetBandGain {
            band: 2,
            gain_db: 500.0,
        },
    )
    .await;
    send(
        &mut stream,
        &IpcCommand::SetBandEnabled {
            band: 3,
            enabled: false,
        },
    )
    .await;
    let live = state.snapshot();
    assert_eq!(live.peq[2].gain_db, 30.0);
    assert!(!live.peq[3].enabled);
    assert_eq!(read_config(&dir.config()).unwrap(), live);

    fs::write(dir.config(), "broken").unwrap();
    let reply = send(&mut stream, &IpcCommand::ReloadConfig).await;
    assert!(matches!(reply, IpcResponse::Error { .. }));
    assert_eq!(
        state.snapshot(),
        live,
        "a failed reload must keep the running config"
    );
}

#[test]
fn startup_creates_a_missing_config_and_backs_up_a_broken_one() {
    let dir = TempDir::new("startup");
    assert_eq!(load_or_create_config(&dir.config()), DspConfig::default());
    assert_eq!(read_config(&dir.config()).unwrap(), DspConfig::default());

    fs::write(dir.config(), "my hand tuned file, with a typo").unwrap();
    assert_eq!(load_or_create_config(&dir.config()), DspConfig::default());
    let backup = fs::read_to_string(dir.0.join("config.toml.bak")).unwrap();
    assert_eq!(backup, "my hand tuned file, with a typo");
}
