# iem-dspd — KZ Castor IEM DSP Daemon

High-performance, low-latency audio DSP pipeline engineered for the KZ Castor IEM.

![KZ DSP Logo](website/logo.png)

## 🏗 System Architecture

```mermaid
graph TD
    classDef daemon fill:#0A0A0A,stroke:#1AA88E,stroke-width:2px,color:#FFF,border-radius:8px;
    classDef cv fill:#0A0A0A,stroke:#C8A2FF,stroke-width:2px,color:#FFF,border-radius:8px;
    classDef ui fill:#0A0A0A,stroke:#555,stroke-width:2px,color:#FFF,border-radius:8px;
    classDef pw fill:#111,stroke:#333,stroke-width:1px,color:#DDD;

    subgraph "External Control"
        UI["iem-ui<br/>(Egui User Interface)"]:::ui
        CV["iem-tracker.py<br/>(OpenCV + MediaPipe)"]:::cv
    end

    subgraph "IEM-DSPD Background Daemon (Rust)"
        IPC["Fast-Path IPC<br/>(Unix Domain Sockets)"]:::daemon
        DSP["Real-Time DSP Engine<br/>(Woodworth HRTF + Freeverb)"]:::daemon
        PW["PipeWire Streams<br/>(Virtual Sink in, Hardware Sink out)"]:::pw

        IPC ==>|Lock-Free Atomic Config Swap| DSP
        DSP <==>|Zero-Allocation Audio Stream| PW
    end

    UI -.->|JSON State Update| IPC
    CV ==>|Real-Time Head Yaw Data| IPC
```

## Install

On a fresh Ubuntu 24.04 machine:

```bash
sudo apt install -y git curl build-essential pkg-config libclang-dev libpipewire-0.3-dev libspa-0.2-dev
curl -sSf https://sh.rustup.rs | sh -s -- -y && . "$HOME/.cargo/env"   # skip if you have Rust 1.88+

git clone https://github.com/brighteyekid/kz-dsp.git
cd kz-dsp
cargo build --release
```

Install the daemon as a user service, and the control panel:

```bash
install -Dm755 target/release/iem-dspd target/release/iem-ui -t ~/.cargo/bin
install -Dm644 systemd/iem-dspd.service -t ~/.config/systemd/user
install -Dm644 iem-ui.desktop -t ~/.local/share/applications
systemctl --user daemon-reload
systemctl --user enable iem-dspd
systemctl --user restart iem-dspd
```

Then choose **KZ Castor DSP** as the output device in your sound settings. The daemon plays the processed audio into your real output device. Run `iem-ui` to tune it.

## Core Features

1. **Native PipeWire Integration:** A virtual sink that feeds your hardware sink within the same audio cycle.
2. **Zero-Allocation Real-Time Thread:** All DSP algorithms operate on pre-allocated memory. A test fails if the audio path allocates or frees.
3. **Parametric Mastering:** 10-band biquad PEQ.
4. **Immersive Spatial Audio:**
   * Woodworth Spherical-Head Model HRTF.
   * Internal LFO-driven auto-spin (orbital audio).
   * Freeverb-style reverb for room acoustics.
5. **Apple Vision Pro-Style World Lock:**
   * External Python script uses OpenCV and MediaPipe to calculate head yaw.
   * Feeds counter-rotation data directly to the Rust DSP fast-path via IPC Unix Socket (avoiding disk I/O).

## Documentation

See the [documentation site](https://kz-dsp.vercel.app/doc/index.html) or [`DOCS.md`](DOCS.md) for configuration and head tracking, and [`architecture.md`](architecture.md) for the design.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```
