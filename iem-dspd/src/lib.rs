//! Library half of `iem-dspd`, split out so integration tests can drive it.

#![forbid(unsafe_code)]

pub mod dsp;
pub mod ipc;
pub mod pw;
pub mod state;
