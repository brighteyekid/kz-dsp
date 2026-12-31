//! `dsp/mod.rs`
pub mod biquad;
pub mod crossfeed;
pub mod engine;
pub mod hrtf;

pub use engine::DspEngine;

/// Zero for NaN, infinities, runaway values and values too small to hear.
///
/// Applied to every feedback path: it stops denormals from slowing the audio thread,
/// and lets a filter recover instead of emitting NaN forever.
#[inline(always)]
fn flush(x: f32) -> f32 {
    let magnitude = x.abs();
    if magnitude > 1e-20 && magnitude < 1e6 {
        x
    } else {
        0.0
    }
}
