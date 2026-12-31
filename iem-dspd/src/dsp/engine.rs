//! `dsp/engine.rs` — RT-safe DSP engine.
//!
//! # Pipeline (per process quantum)
//! ```text
//! Input (interleaved stereo f32)
//!   ↓
//!   [1] 10-band DF2T PEQ cascade (L + R independently)
//!   ↓
//!   [2] Spatial processing — one of:
//!       • Off       → straight stereo passthrough
//!       • Crossfeed → BS2B loudspeaker crossfeed simulation
//!       • Hrtf      → Woodworth spherical-head binaural model
//!   ↓
//!   [3] Output gain and safety limit
//!   ↓
//! Output (interleaved stereo f32, same buffer)
//! ```
//!
//! **No heap allocations. No mutex acquisition. No system calls.**

use std::sync::Arc;

use arc_swap::Guard;
use iem_common::{DspConfig, PeqBand, SpatialMode, MAX_PEQ_BANDS};

use super::{biquad::BiquadFilter, crossfeed::CrossfeedProcessor, flush, hrtf::HrtfProcessor};
use crate::state::SharedState;

/// Hard limit on output samples (+12 dBFS). Float audio may pass 1.0 and be turned
/// down later in the graph, so this only catches runaway values.
pub const OUTPUT_LIMIT: f32 = 4.0;

pub struct DspEngine {
    /// Fixed for the life of the engine: the PipeWire stream is negotiated once.
    fs: f32,

    peq_l: [BiquadFilter; MAX_PEQ_BANDS],
    peq_r: [BiquadFilter; MAX_PEQ_BANDS],
    active_bands: usize,

    output_gain: f32,

    /// BS2B crossfeed (active when mode == Crossfeed).
    crossfeed: CrossfeedProcessor,
    /// HRTF binaural model (active when mode == Hrtf).
    hrtf: HrtfProcessor,

    state: Arc<SharedState>,
    /// The config the fields above were computed from.
    applied: Arc<DspConfig>,
}

impl DspEngine {
    pub fn new(state: Arc<SharedState>) -> Self {
        let cfg = Guard::into_inner(state.load());
        let fs = cfg.sample_rate as f32;

        let mut engine = Self {
            fs,
            peq_l: [BiquadFilter::identity(); MAX_PEQ_BANDS],
            peq_r: [BiquadFilter::identity(); MAX_PEQ_BANDS],
            active_bands: 0,
            output_gain: 1.0,
            crossfeed: CrossfeedProcessor::new(&cfg.crossfeed, fs),
            hrtf: HrtfProcessor::new(&cfg.spatial.hrtf, fs),
            applied: Arc::clone(&cfg),
            state,
        };
        engine.apply_config(&cfg);
        engine
    }

    fn apply_config(&mut self, cfg: &DspConfig) {
        self.active_bands = cfg.peq.len().min(MAX_PEQ_BANDS);
        let off = PeqBand {
            enabled: false,
            ..PeqBand::default()
        };
        let bands = cfg.peq.iter().chain(std::iter::repeat(&off));
        for ((l, r), band) in self.peq_l.iter_mut().zip(&mut self.peq_r).zip(bands) {
            l.set_band(band, self.fs);
            r.set_band(band, self.fs);
        }

        self.output_gain = 10_f32.powf(cfg.output_gain_db / 20.0);
        self.crossfeed.update(&cfg.crossfeed, self.fs);
        self.hrtf.update(&cfg.spatial.hrtf);
    }

    /// Process interleaved stereo in place. Runs on the audio thread.
    pub fn process_block(&mut self, buf: &mut [f32]) {
        // ── 0. Lock-free config update check ──────────────────────────────────
        let latest = self.state.load();
        if !Arc::ptr_eq(&latest, &self.applied) {
            let latest = Guard::into_inner(latest);
            self.apply_config(&latest);
            // `SharedState` still holds the old config, so this drop never frees memory.
            self.applied = latest;
        }
        self.hrtf.set_head_yaw(self.state.head_yaw());

        // ── 1. PEQ (both channels, per-frame) ─────────────────────────────────
        let n = self.active_bands;
        for frame in buf.as_chunks_mut::<2>().0 {
            let (mut l, mut r) = (flush(frame[0]), flush(frame[1]));
            for (fl, fr) in self.peq_l[..n].iter_mut().zip(&mut self.peq_r[..n]) {
                l = fl.process_sample(l);
                r = fr.process_sample(r);
            }
            frame[0] = l;
            frame[1] = r;
        }

        // ── 2. Spatial processing ─────────────────────────────────────────────
        match self.applied.spatial.mode {
            SpatialMode::Off => { /* passthrough */ }
            SpatialMode::Crossfeed => self.crossfeed.process_stereo_block(buf),
            SpatialMode::Hrtf => self.hrtf.process_stereo_block(buf),
        }

        // ── 3. Output gain and safety limit ───────────────────────────────────
        for s in buf.iter_mut() {
            *s = flush(*s * self.output_gain).clamp(-OUTPUT_LIMIT, OUTPUT_LIMIT);
        }
    }
}
