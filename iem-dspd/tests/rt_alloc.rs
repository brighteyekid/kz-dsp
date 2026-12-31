//! Proves the audio path neither allocates nor frees, including while configs are
//! swapped under it. Alone in this file because it replaces the global allocator.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::Arc,
};

use iem_common::{DspConfig, SpatialMode};
use iem_dspd::{dsp::DspEngine, state::SharedState};

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: forwards to `System` unchanged; the counter is a const-initialised
// thread-local `Cell`, which itself never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.set(CALLS.get() + 1);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CALLS.set(CALLS.get() + 1);
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn audio_path_never_touches_the_heap() {
    let state = Arc::new(SharedState::new(DspConfig::default()));
    let mut engine = DspEngine::new(Arc::clone(&state));
    let mut buf = [0.25f32; 1024];

    let mut process = || {
        let before = CALLS.get();
        engine.process_block(&mut buf);
        CALLS.get() - before
    };
    process(); // arc-swap registers each thread once, on its first load

    for i in 0..300 {
        state.set_head_yaw(i as f32);
        let mode = [SpatialMode::Off, SpatialMode::Crossfeed, SpatialMode::Hrtf][i % 3];
        // Two edits per block: one config is retired without the engine ever seeing it.
        for gain in [-1.0, -2.0] {
            state
                .update(None, |c| {
                    c.spatial.mode = mode;
                    c.output_gain_db = gain;
                    Ok::<_, ()>(())
                })
                .unwrap();
        }
        assert_eq!(process(), 0, "heap use in block {i}");
    }
}
