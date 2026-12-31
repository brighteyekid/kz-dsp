# Technical Architecture: KZ DSP

This document outlines the technical design decisions and system architecture for the `kz-dsp` project.

## 1. Zero-Allocation Real-Time Philosophy
Audio glitches (xruns) happen when the DSP thread blocks. The most common cause of blocking in high-level languages is memory allocation.
In `iem-dspd`, the `process_stereo_block` function is strictly bounded.
*   **Biquad Filters:** Statically sized array of 10 bands per channel. State (`s1`, `s2`) is mutated in place.
*   **HRTF Delay Lines:** Fixed-size ring buffers, large enough for a 3x head at 192 kHz. The delay is rounded to a whole sample.
*   **FDN Reverb:** The Freeverb-style delay lines are sized maximally on startup. The room size parameter only alters the feedback scaling, not the memory allocation.
*   **IPC Hot-Swapping:** `ArcSwap` from the `arc-swap` crate is used to swap the `DspConfig` pointer atomically. The RT thread reads the pointer without locking a mutex. Replaced configs stay in a list owned by the writer until the audio thread lets go of them, so freeing never happens on the audio thread.
*   **Bad numbers:** Parameters are clamped before any coefficient is computed. Every feedback path zeroes NaN, infinities, runaway values and denormals, and the output is limited to +12 dBFS.

## 2. PipeWire Integration
PipeWire represents modern Linux audio. Instead of using ALSA directly, we use the `libpipewire` bindings via the `pw` module.
*   The daemon creates a virtual sink, `iem-dspd`, that applications (like browsers or Spotify) output to.
*   The daemon applies the DSP chain.
*   A second stream, `iem-dspd.output`, plays the result into the default hardware sink in the same cycle. Both streams share a `node.link-group`, so the session manager never routes the output back into our own sink.
*   PipeWire gives the audio thread its real-time priority.

## 3. World-Locked Spatial Audio
Creating an "out-of-head" experience requires more than just EQ. It requires simulating how sound waves hit the human head.

### The Woodworth Model
The Woodworth spherical head model calculates the Inter-aural Time Delay (ITD). 
If a sound is at 90 degrees (hard right), it hits the right ear immediately, but must travel *around* the curve of the head to reach the left ear. The delay `t` is calculated as `(r / c) * (theta + sin(theta))` where `r` is head radius and `c` is the speed of sound.
We implement this as a whole-sample delay on the far ear.

### Low-Latency Head Tracking
To keep the soundstage locked to the physical room:
1. `iem-tracker.py` uses MediaPipe's `FaceLandmarker` task to extract a 4x4 facial transformation matrix.
2. Euler angles are derived to find the head yaw.
3. The yaw is sent via a 4-byte length-prefixed JSON frame over `$XDG_RUNTIME_DIR/iem-dspd.sock`.
4. The daemon's IPC thread intercepts `SetHeadYaw`. It stores the angle in one atomic, without rebuilding the config or writing to disk.
5. The audio thread subtracts the yaw from the virtual speaker azimuths, achieving counter-rotation.
