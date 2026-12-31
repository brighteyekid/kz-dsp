//! `ipc/mod.rs` — Async IPC server (tokio UnixDomainSocket).
//!
//! Protocol: 4-byte LE length-prefixed JSON frames.
//! Each connection is handled in its own task.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use iem_common::{
    encode_frame, parse_frame_len, DspConfig, IpcCommand, IpcResponse, PeqBand, MAX_FRAME_LEN,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use tracing::{error, info, warn};

use crate::state::{read_config, SharedState};

/// Run the IPC server — binds the Unix socket and handles connections.
pub async fn run_server(
    socket_path: PathBuf,
    state: Arc<SharedState>,
    cfg_disk_path: PathBuf,
) -> anyhow::Result<()> {
    let listener = UnixListener::bind(&socket_path)?;
    fs::set_permissions(&socket_path, Permissions::from_mode(0o600))?;
    info!("IPC server listening at {:?}", socket_path);

    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let state = Arc::clone(&state);
                let path = cfg_disk_path.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, state, path).await {
                        warn!("IPC connection error: {e}");
                    }
                });
            }
            Err(e) => {
                error!("IPC accept error: {e}");
            }
        }
    }
}

async fn handle_connection(
    mut stream: UnixStream,
    state: Arc<SharedState>,
    cfg_disk_path: PathBuf,
) -> anyhow::Result<()> {
    loop {
        // ── Read 4-byte length header ──────────────────────────────────────
        let mut header = [0u8; 4];
        match stream.read_exact(&mut header).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        }

        let len = parse_frame_len(&header) as usize;
        if len > MAX_FRAME_LEN {
            warn!("IPC frame too large ({len} bytes), closing connection.");
            break;
        }

        // ── Read payload ───────────────────────────────────────────────────
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await?;

        let cmd: IpcCommand = match serde_json::from_slice(&payload) {
            Ok(c) => c,
            Err(e) => {
                let resp = IpcResponse::Error {
                    message: format!("Parse error: {e}"),
                };
                stream.write_all(&encode_frame(&resp)).await?;
                continue;
            }
        };

        // ── Dispatch command ───────────────────────────────────────────────
        let resp = dispatch(cmd, &state, &cfg_disk_path);

        // ── Send response ──────────────────────────────────────────────────
        stream.write_all(&encode_frame(&resp)).await?;
    }

    Ok(())
}

fn dispatch(cmd: IpcCommand, state: &SharedState, disk_path: &Path) -> IpcResponse {
    let result = match cmd {
        IpcCommand::GetConfig => {
            return IpcResponse::Config {
                config: state.snapshot(),
            }
        }

        IpcCommand::SetConfig { config } => state.update(Some(disk_path), |current| {
            let head_yaw_deg = current.spatial.hrtf.head_yaw_deg;
            *current = config;
            current.spatial.hrtf.head_yaw_deg = head_yaw_deg;
            Ok(())
        }),

        IpcCommand::SetBandEnabled { band, enabled } => state.update(Some(disk_path), |cfg| {
            find_band(cfg, band)?.enabled = enabled;
            Ok(())
        }),

        IpcCommand::SetBandGain { band, gain_db } => state.update(Some(disk_path), |cfg| {
            find_band(cfg, band)?.gain_db = gain_db;
            Ok(())
        }),

        IpcCommand::SetHeadYaw { yaw_deg } => {
            state.set_head_yaw(yaw_deg);
            Ok(())
        }

        IpcCommand::ReloadConfig => state.update(None, |current| {
            *current = read_config(disk_path).map_err(|e| format!("{e:#}"))?;
            state.set_head_yaw(current.spatial.hrtf.head_yaw_deg);
            Ok(())
        }),

        IpcCommand::Shutdown => {
            info!("Shutdown requested via IPC.");
            std::process::exit(0);
        }
    };
    match result {
        Ok(()) => IpcResponse::Ok,
        Err(message) => IpcResponse::Error { message },
    }
}

fn find_band(cfg: &mut DspConfig, band: usize) -> Result<&mut PeqBand, String> {
    cfg.peq
        .get_mut(band)
        .ok_or_else(|| format!("Band {band} out of range"))
}
