//! `iem-common` — Shared types and IPC protocol for iem-dspd / iem-ui.
//!
//! The `sanitized` methods never allocate on the per-section structs, so the
//! daemon's audio thread can call them before computing coefficients.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The engine runs at most this many EQ bands.
pub const MAX_PEQ_BANDS: usize = 10;

/// Longest crossfeed delay in samples (2 ms at 192 kHz).
pub const MAX_CROSSFEED_DELAY: usize = 384;

/// Largest IPC payload either side accepts.
pub const MAX_FRAME_LEN: usize = 1024 * 1024;

/// Clamp `x`, replacing NaN and infinities with `fallback`.
fn clamp_or(x: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if x.is_finite() {
        x.clamp(min, max)
    } else {
        fallback
    }
}

/// Wrap an angle into `[-180, 180]`. Non-finite input becomes 0 (straight ahead).
pub fn normalize_degrees(deg: f32) -> f32 {
    if !deg.is_finite() {
        0.0
    } else if deg.abs() <= 180.0 {
        deg
    } else {
        (deg + 180.0).rem_euclid(360.0) - 180.0
    }
}

// ---------------------------------------------------------------------------
// TOML configuration schema
// ---------------------------------------------------------------------------

/// Top-level config, loaded from `~/.config/iem-dspd/config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DspConfig {
    /// Sample rate the daemon negotiates with PipeWire. Read at daemon start.
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,

    /// Requested block size in frames, a latency hint for PipeWire. Read at daemon start.
    #[serde(default = "default_quantum")]
    pub quantum: u32,

    /// Up to [`MAX_PEQ_BANDS`] parametric EQ bands (L + R processed identically).
    pub peq: Vec<PeqBand>,

    /// BS2B crossfeed settings.
    #[serde(default)]
    pub crossfeed: CrossfeedConfig,

    /// HRTF binaural spatial settings.
    #[serde(default)]
    pub spatial: SpatialConfig,

    /// Output gain in dB applied after all DSP (avoid clipping).
    #[serde(default)]
    pub output_gain_db: f32,
}

fn default_sample_rate() -> u32 {
    48_000
}
/// `PipeWire`'s own default. At 256, browsers miss the deadline and audio drops out.
fn default_quantum() -> u32 {
    1024
}

/// Biquad filter type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterType {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
    AllPass,
}

/// One parametric EQ band.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeqBand {
    /// Centre / corner frequency in Hz.
    pub freq: f32,
    /// Gain in dB (ignored for LP/HP/Notch/AP).
    pub gain_db: f32,
    /// Q factor.
    pub q: f32,
    /// Filter type.
    #[serde(rename = "type")]
    pub filter_type: FilterType,
    /// Enable / disable without removing from config.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Default for PeqBand {
    /// A flat band: enabled, but with no audible effect until it gets gain.
    fn default() -> Self {
        Self {
            freq: 1_000.0,
            gain_db: 0.0,
            q: 0.71,
            filter_type: FilterType::Peaking,
            enabled: true,
        }
    }
}

impl PeqBand {
    /// Bring every value into the range where the biquad maths is stable at `fs`.
    pub fn sanitized(self, fs: f32) -> Self {
        let d = Self::default();
        // 0.49 of the sample rate, just under Nyquist.
        let max_freq = fs * 0.49;
        Self {
            freq: clamp_or(self.freq, 10.0, max_freq, d.freq),
            gain_db: clamp_or(self.gain_db, -30.0, 30.0, d.gain_db),
            q: clamp_or(self.q, 0.1, 20.0, d.q),
            ..self
        }
    }
}

/// BS2B (Bauer stereophonic-to-binaural) crossfeed parameters.
///
/// Active when `spatial.mode` is `crossfeed`. Unknown keys are allowed here because
/// config files from 1.0 carry an `enabled` key that no longer has a meaning.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrossfeedConfig {
    /// Low-pass cutoff frequency for the crossfeed shelf (Hz). Typical: 700 Hz.
    pub cutoff_hz: f32,
    /// Feed level: gain of the cross-channel signal [0.0 – 1.0]. Typical: 0.45.
    pub feed_level: f32,
    /// Inter-aural time delay in samples, rounded to a whole sample. Typical: 0.3 ms @ 48 kHz ≈ 14.
    pub delay_samples: f32,
}

impl Default for CrossfeedConfig {
    fn default() -> Self {
        Self {
            cutoff_hz: 700.0,
            feed_level: 0.45,
            delay_samples: 14.4,
        }
    }
}

impl CrossfeedConfig {
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        Self {
            cutoff_hz: clamp_or(self.cutoff_hz, 20.0, 20_000.0, d.cutoff_hz),
            feed_level: clamp_or(self.feed_level, 0.0, 1.0, d.feed_level),
            delay_samples: clamp_or(
                self.delay_samples,
                0.0,
                (MAX_CROSSFEED_DELAY - 1) as f32,
                d.delay_samples,
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// HRTF / Spatial audio config
// ---------------------------------------------------------------------------

/// Which spatial processing mode is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpatialMode {
    /// No spatial processing (straight stereo after PEQ).
    #[default]
    Off,
    /// BS2B loudspeaker crossfeed simulation.
    Crossfeed,
    /// Full HRTF binaural rendering (Woodworth spherical-head model).
    Hrtf,
}

/// Parameters for HRTF-based binaural spatialization.
///
/// The stereo signal is treated as two virtual speakers at configurable
/// azimuth/elevation angles.  The Woodworth spherical-head model computes
/// ITD (delay) and ILD (shelf gain); a pinna notch adds elevation cues.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HrtfConfig {
    /// Azimuth of the left virtual speaker in degrees.
    /// 0° = front, -90° = hard left, 180° = directly behind.
    pub left_azimuth_deg: f32,

    /// Azimuth of the right virtual speaker in degrees.
    pub right_azimuth_deg: f32,

    /// Elevation of both virtual speakers in degrees.
    /// 0° = horizontal, +90° = directly above.
    pub elevation_deg: f32,

    /// Wet/dry mix [0.0 – 1.0]. 1.0 = full HRTF, 0.0 = bypass.
    pub wet: f32,

    /// Scale of the head (1.0 = average adult). Larger = more ITD depth.
    pub head_scale: f32,

    /// Auto-rotation speed in Hz (0.0 = stationary).
    pub auto_spin_hz: f32,

    /// Room reflection level (0.0 = anechoic, 1.0 = concert hall).
    pub room_reverb: f32,

    /// Head yaw in degrees. Positive = looking right. The value on disk is the
    /// starting yaw; `SetHeadYaw` replaces it while the daemon runs.
    pub head_yaw_deg: f32,
}

impl Default for HrtfConfig {
    fn default() -> Self {
        Self {
            left_azimuth_deg: -30.0,
            right_azimuth_deg: 30.0,
            elevation_deg: 0.0,
            wet: 1.0,
            head_scale: 1.0,
            auto_spin_hz: 0.0,
            room_reverb: 0.0,
            head_yaw_deg: 0.0,
        }
    }
}

impl HrtfConfig {
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let azimuth = |deg: f32, fallback| {
            if deg.is_finite() {
                normalize_degrees(deg)
            } else {
                fallback
            }
        };
        Self {
            left_azimuth_deg: azimuth(self.left_azimuth_deg, d.left_azimuth_deg),
            right_azimuth_deg: azimuth(self.right_azimuth_deg, d.right_azimuth_deg),
            elevation_deg: clamp_or(self.elevation_deg, -90.0, 90.0, d.elevation_deg),
            wet: clamp_or(self.wet, 0.0, 1.0, d.wet),
            head_scale: clamp_or(self.head_scale, 0.1, 3.0, d.head_scale),
            auto_spin_hz: clamp_or(self.auto_spin_hz, 0.0, 20.0, d.auto_spin_hz),
            room_reverb: clamp_or(self.room_reverb, 0.0, 1.0, d.room_reverb),
            head_yaw_deg: normalize_degrees(self.head_yaw_deg),
        }
    }
}

/// Combined spatial config sent in the IPC payload.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct SpatialConfig {
    /// Active spatial mode.
    pub mode: SpatialMode,
    /// HRTF parameters (used when mode == Hrtf).
    pub hrtf: HrtfConfig,
}

// ---------------------------------------------------------------------------
// IPC protocol — simple length-prefixed JSON over Unix Domain Socket
// ---------------------------------------------------------------------------

/// Commands sent from UI → Daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    /// Replace the entire running config atomically. `head_yaw_deg` is ignored,
    /// so a client holding an old snapshot cannot jerk the tracked stage.
    SetConfig { config: DspConfig },
    /// Toggle a single PEQ band by index.
    SetBandEnabled { band: usize, enabled: bool },
    /// Set a single PEQ band gain.
    SetBandGain { band: usize, gain_db: f32 },
    /// Fast-path realtime head tracking update (does not write to disk).
    SetHeadYaw { yaw_deg: f32 },
    /// Reload config from disk.
    ReloadConfig,
    /// Ask daemon to send back its current config.
    GetConfig,
    /// Graceful shutdown.
    Shutdown,
}

/// Responses sent from Daemon → UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "resp", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok,
    Config { config: DspConfig },
    Error { message: String },
}

// ---------------------------------------------------------------------------
// IPC framing helpers (sync; used by both ends)
// ---------------------------------------------------------------------------

/// Where the daemon listens: the per-user runtime directory, which other users
/// cannot write to. Falls back to `/tmp` outside a login session.
/// `iem-tracker.py` mirrors this.
pub fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
        .join("iem-dspd.sock")
}

/// Write one IPC frame: 4-byte little-endian length prefix + JSON payload.
pub fn encode_frame(msg: &impl Serialize) -> Vec<u8> {
    let json = serde_json::to_vec(msg).expect("IPC serialization failed");
    let mut buf = Vec::with_capacity(4 + json.len());
    let len = json.len() as u32;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&json);
    buf
}

/// Parse the length prefix from the first 4 bytes.
pub fn parse_frame_len(header: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*header)
}

// ---------------------------------------------------------------------------
// Default KZ Castor tuning profile
// ---------------------------------------------------------------------------

impl Default for DspConfig {
    fn default() -> Self {
        Self::kz_castor_default()
    }
}

impl DspConfig {
    /// Bring every value into its supported range. Call on any config that came
    /// from a file or a socket.
    pub fn sanitized(mut self) -> Self {
        if !(8_000..=192_000).contains(&self.sample_rate) {
            self.sample_rate = default_sample_rate();
        }
        if !(16..=8_192).contains(&self.quantum) {
            self.quantum = default_quantum();
        }
        self.output_gain_db = clamp_or(self.output_gain_db, -60.0, 12.0, 0.0);
        self.peq.truncate(MAX_PEQ_BANDS);
        for band in &mut self.peq {
            *band = band.sanitized(self.sample_rate as f32);
        }
        self.crossfeed = self.crossfeed.sanitized();
        self.spatial.hrtf = self.spatial.hrtf.sanitized();
        self
    }

    /// Factory preset: KZ Castor — measured Harman-target correction.
    ///
    /// Measurements sourced from AutoEQ / squig.link community data.
    /// Bands ordered from low to high frequency.
    pub fn kz_castor_default() -> Self {
        Self {
            sample_rate: 48_000,
            quantum: default_quantum(),
            output_gain_db: -3.0,
            crossfeed: CrossfeedConfig::default(),
            spatial: SpatialConfig {
                mode: SpatialMode::Hrtf,
                hrtf: HrtfConfig {
                    room_reverb: 0.2, // Touch of room feel by default
                    ..HrtfConfig::default()
                },
            },
            peq: vec![
                // Band 1 – Sub-bass shelf boost
                PeqBand {
                    freq: 55.0,
                    gain_db: 3.5,
                    q: 0.71,
                    filter_type: FilterType::LowShelf,
                    enabled: true,
                },
                // Band 2 – Mid-bass reduction
                PeqBand {
                    freq: 200.0,
                    gain_db: -2.5,
                    q: 1.00,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 3 – Upper-bass bloom cut
                PeqBand {
                    freq: 400.0,
                    gain_db: -1.8,
                    q: 1.20,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 4 – Lower-mid warmth
                PeqBand {
                    freq: 900.0,
                    gain_db: 1.0,
                    q: 1.50,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 5 – Pinna shadow notch
                PeqBand {
                    freq: 1_800.0,
                    gain_db: -2.0,
                    q: 2.00,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 6 – Presence boost (3–4 kHz Harman target)
                PeqBand {
                    freq: 3_200.0,
                    gain_db: 3.0,
                    q: 1.20,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 7 – 5 kHz dip (KZ Castor energy spike)
                PeqBand {
                    freq: 5_000.0,
                    gain_db: -4.5,
                    q: 2.50,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 8 – 8 kHz air boost
                PeqBand {
                    freq: 8_000.0,
                    gain_db: 2.5,
                    q: 2.00,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 9 – 10 kHz BA harshness notch
                PeqBand {
                    freq: 10_000.0,
                    gain_db: -3.0,
                    q: 3.00,
                    filter_type: FilterType::Peaking,
                    enabled: true,
                },
                // Band 10 – Air shelf
                PeqBand {
                    freq: 16_000.0,
                    gain_db: 2.0,
                    q: 0.71,
                    filter_type: FilterType::HighShelf,
                    enabled: true,
                },
            ],
        }
    }
}
