//! State shared between the IPC server and the real-time audio thread.

use std::{
    fs,
    io::ErrorKind,
    path::Path,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};

use anyhow::Context;
use arc_swap::{ArcSwap, Guard};
use iem_common::{normalize_degrees, DspConfig};
use tracing::{error, info, warn};

pub struct SharedState {
    config: ArcSwap<DspConfig>,
    /// `f32` bits. Kept out of `config` so 30 Hz head tracking neither rebuilds the
    /// filters nor races with edits from the UI.
    head_yaw: AtomicU32,
    /// Replaced configs the audio thread may still hold. They are freed here, on a
    /// writer's thread, so the audio thread never runs the deallocator. The lock also
    /// serialises writers; the audio thread never takes it.
    retired: Mutex<Vec<Arc<DspConfig>>>,
}

impl SharedState {
    pub fn new(config: DspConfig) -> Self {
        let config = config.sanitized();
        Self {
            head_yaw: AtomicU32::new(config.spatial.hrtf.head_yaw_deg.to_bits()),
            config: ArcSwap::from_pointee(config),
            retired: Mutex::new(Vec::new()),
        }
    }

    /// Current config. Lock-free, safe on the audio thread.
    pub fn load(&self) -> Guard<Arc<DspConfig>> {
        self.config.load()
    }

    /// Current head yaw in degrees. Lock-free, safe on the audio thread.
    pub fn head_yaw(&self) -> f32 {
        f32::from_bits(self.head_yaw.load(Ordering::Relaxed))
    }

    pub fn set_head_yaw(&self, deg: f32) {
        self.head_yaw
            .store(normalize_degrees(deg).to_bits(), Ordering::Relaxed);
    }

    /// Copy of the current config with the live head yaw filled in.
    pub fn snapshot(&self) -> DspConfig {
        let mut config = DspConfig::clone(&self.load());
        config.spatial.hrtf.head_yaw_deg = self.head_yaw();
        config
    }

    /// Edit the config, publish it to the audio thread and, if `disk_path` is given,
    /// persist it. Nothing changes when `edit` fails.
    pub fn update<E>(
        &self,
        disk_path: Option<&Path>,
        edit: impl FnOnce(&mut DspConfig) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut retired = self.retired.lock().unwrap();
        let mut config = DspConfig::clone(&self.load());
        edit(&mut config)?;
        let config = Arc::new(config.sanitized());

        retired.push(self.config.swap(Arc::clone(&config)));
        // A count of one means only this list still holds the config.
        retired.retain(|old| Arc::strong_count(old) > 1);

        if let Some(path) = disk_path {
            if let Err(e) = write_config(&config, path) {
                warn!("Failed to persist config: {e:#}");
            }
        }
        Ok(())
    }
}

/// Read and sanitize a config file.
pub fn read_config(path: &Path) -> anyhow::Result<DspConfig> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let config: DspConfig =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(config.sanitized())
}

/// Load the config at startup. A missing file is created from the default preset. An
/// unreadable one is copied to `config.toml.bak`, because the next save replaces it.
pub fn load_or_create_config(path: &Path) -> DspConfig {
    let err = match read_config(path) {
        Ok(config) => return config,
        Err(e) => e,
    };
    let config = DspConfig::default();
    let missing = err
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == ErrorKind::NotFound);
    if missing {
        info!("No config at {path:?}. Writing KZ Castor defaults.");
        if let Err(e) = write_config(&config, path) {
            warn!("Failed to write default config: {e:#}");
        }
    } else {
        error!("{err:#}. Using KZ Castor defaults.");
        if let Err(e) = fs::copy(path, path.with_extension("toml.bak")) {
            warn!("Failed to back up the unreadable config: {e}");
        }
    }
    config
}

/// Write through a temporary file, so a crash cannot leave a half-written config.
fn write_config(config: &DspConfig, path: &Path) -> anyhow::Result<()> {
    let text = toml::to_string_pretty(config)?;
    // Follow a symlinked config (dotfiles) instead of replacing the link.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}
