# KZ Castor DSP - Complete Documentation

## Overview
KZ Castor DSP is a high-performance, ultra-low-latency Linux audio engine built specifically for the KZ Castor IEMs. It adds a PipeWire sink that processes audio and plays it into your real output device, with native Parametric EQ, BS2B Crossfeed, and a full 3D Spatial Audio suite including Woodworth HRTF and Freeverb FDN.

## Repository
**GitHub:** [https://github.com/brighteyekid/kz-dsp.git](https://github.com/brighteyekid/kz-dsp.git)

## Components

### 1. `iem-dspd` (The Daemon)
A headless background service written in pure Rust. 
*   **Zero-Allocation RT Path:** Memory is pre-allocated. The audio callback never calls the memory allocator.
*   **Unix Domain Sockets IPC:** Receives config updates via `$XDG_RUNTIME_DIR/iem-dspd.sock`, readable only by your user.

### 2. `iem-ui` (The GUI)
A lightweight Egui-based graphical interface for tuning parameters.
*   10-Band Biquad Filter interface.
*   BS2B cutoff/feed level control.
*   3D Spatial Audio pad (Radar interface).

### 3. `iem-tracker.py` (The Spatial Tracker)
A Python module utilizing `mediapipe.tasks.vision.FaceLandmarker` to estimate true 3D head yaw coordinates from a webcam.
*   Pushes head yaw to the daemon once per webcam frame.
*   Produces the "World Locked" Apple Vision Pro audio experience.

## Building and Deployment

### Build
On a fresh Ubuntu 24.04 machine:
```bash
sudo apt install -y git curl build-essential pkg-config libclang-dev libpipewire-0.3-dev libspa-0.2-dev
curl -sSf https://sh.rustup.rs | sh -s -- -y && . "$HOME/.cargo/env"   # skip if you have Rust 1.88+

git clone https://github.com/brighteyekid/kz-dsp.git
cd kz-dsp
cargo build --release
```

### Install and start
```bash
install -Dm755 target/release/iem-dspd target/release/iem-ui -t ~/.cargo/bin
install -Dm644 systemd/iem-dspd.service -t ~/.config/systemd/user
install -Dm644 iem-ui.desktop -t ~/.local/share/applications
systemctl --user daemon-reload
systemctl --user enable iem-dspd
systemctl --user restart iem-dspd
```
Then choose **KZ Castor DSP** as the output device in your sound settings. The daemon follows your real output device automatically. Logs: `journalctl --user -u iem-dspd`.

Upgrading from an older build: install the binaries *and* the service file, because the control socket moved from `/tmp` to `$XDG_RUNTIME_DIR`.

### Configuration
Settings live in `~/.config/iem-dspd/config.toml`, created on first start with the KZ Castor preset. [`config/config.toml`](config/config.toml) is a commented copy.

*   `spatial.mode` selects `"off"`, `"crossfeed"` (BS2B) or `"hrtf"`.
*   Out-of-range numbers are clamped. A file with unknown keys or bad syntax is rejected: the daemon logs why, copies the file to `config.toml.bak` and starts with the preset.
*   `sample_rate` and `quantum` are read at start, so restart the daemon after changing them.

### Head Tracker Setup
```bash
sudo apt install -y python3-venv
python3 -m venv .venv
source .venv/bin/activate
pip install -r requirements.txt
python3 iem-tracker.py
```

## Spatial Audio Math (HRTF)
The engine utilizes a spherical-head model (Woodworth formula) combined with frequency-dependent IIR shelves and a pinna notch filter to synthesize externalized audio.
*   **ITD (Inter-aural Time Delay):** Delay line calculated based on the speed of sound and the virtual listener's head radius.
*   **ILD (Inter-aural Level Difference):** High-shelf filters simulate acoustic shadowing caused by the physical head.
*   **Auto-Spin:** An internal LFO orbits the virtual sound source 360 degrees around the listener's head, completely inside the zero-allocation path.
