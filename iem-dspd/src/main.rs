//! `iem-dspd` — headless audio DSP daemon for KZ Castor IEM tuning.
//!
//! Architecture:
//! ```text
//!  iem-ui, iem-tracker.py
//!         │ Unix domain socket
//!  ┌──────▼──────┐    SharedState     ┌──────────────────────┐
//!  │ IPC server  │───────────────────→│ Audio thread         │
//!  │ (tokio)     │  lock-free reads   │ EQ → spatial → gain  │
//!  └─────────────┘                    └──────────────────────┘
//!
//!  apps ──→ "iem-dspd" sink ──→ DSP ──→ default hardware sink
//! ```

use std::{os::unix::net::UnixStream, path::PathBuf, sync::Arc};

use iem_common::socket_path;
use iem_dspd::{
    ipc, pw,
    state::{load_or_create_config, SharedState},
};
use tracing::{error, info};
use tracing_subscriber::{filter::LevelFilter, EnvFilter};

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("iem-dspd")
        .join("config.toml")
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    info!(
        "iem-dspd starting — KZ Castor DSP daemon v{}",
        env!("CARGO_PKG_VERSION")
    );

    let socket_path = socket_path();
    if UnixStream::connect(&socket_path).is_ok() {
        anyhow::bail!("iem-dspd is already running");
    }
    if socket_path.exists() {
        std::fs::remove_file(&socket_path)?;
    }

    let cfg_path = config_path();
    let state = Arc::new(SharedState::new(load_or_create_config(&cfg_path)));

    // Build tokio runtime for IPC — does NOT touch the RT audio thread.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("iem-ipc")
        .enable_all()
        .build()?;

    let ipc_state = Arc::clone(&state);
    rt.spawn(async move {
        if let Err(e) = ipc::run_server(socket_path, ipc_state, cfg_path).await {
            error!("IPC server error: {e}");
            std::process::exit(1);
        }
    });

    // Blocks: the PipeWire main loop runs on this thread.
    pw::run_pipewire_main_loop(state)
}
