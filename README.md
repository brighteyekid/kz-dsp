<p align="center"><img src="website/icon.svg" width="96" alt=""></p>
<h1 align="center">KZ Castor DSP</h1>
<p align="center">Hear your earphones like speakers in a room.</p>
<p align="center"><a href="https://github.com/brighteyekid/kz-dsp/actions/workflows/ci.yml"><img src="https://github.com/brighteyekid/kz-dsp/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a> <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a></p>
<p align="center"><a href="https://kz-dsp.vercel.app/">Website</a> &nbsp; <a href="https://kz-dsp.vercel.app/doc/">Guide</a> &nbsp; <a href="architecture.md">Architecture</a> &nbsp; <a href="CHANGELOG.md">Changelog</a></p>

A Linux audio processor for in-ear monitors, written in Rust for PipeWire.

- **Equalizer:** up to ten bands, with a default preset for the KZ Castor.
- **Spatial audio:** 3D speaker positioning (Woodworth spherical-head model with optional room reverb) or BS2B crossfeed.
- **Head tracking:** an optional webcam script keeps the virtual speakers in place while your head turns.

## Install

Build it on Ubuntu 24.04, or download a [ready-made build](https://github.com/brighteyekid/kz-dsp/releases/latest), unpack it and skip to the second step:

```bash
sudo apt install -y git curl build-essential pkg-config libclang-dev libpipewire-0.3-dev libspa-0.2-dev
curl -sSf https://sh.rustup.rs | sh -s -- -y && . "$HOME/.cargo/env"   # skip if you have Rust 1.88+

git clone https://github.com/brighteyekid/kz-dsp.git
cd kz-dsp
cargo build --release
```

Install and start it:

```bash
install -Dm755 target/release/iem-dspd target/release/iem-ui -t ~/.cargo/bin
install -Dm644 systemd/iem-dspd.service -t ~/.config/systemd/user
install -Dm644 iem-ui.desktop -t ~/.local/share/applications
install -Dm644 website/icon.svg ~/.local/share/icons/hicolor/scalable/apps/iem-ui.svg
systemctl --user daemon-reload
systemctl --user enable iem-dspd
systemctl --user restart iem-dspd
```

Choose **KZ Castor DSP** as the output device in your sound settings. Start at a low volume. Open **KZ Castor DSP** from your applications, or run `iem-ui`, to adjust the sound.

The [guide](https://kz-dsp.vercel.app/doc/) covers settings, head tracking, scripting, troubleshooting and uninstalling.

## How it fits together

```mermaid
graph LR
    Apps[Your apps] --> Sink
    subgraph iem-dspd
        Sink[Virtual sink] --> EQ --> Spatial[Spatial audio] --> Gain[Gain and limit]
    end
    Gain --> Out[Your output device]
    UI[iem-ui] -. settings .-> iem-dspd
    Tracker[iem-tracker.py] -. head yaw .-> iem-dspd
```

| Path | Contents |
| --- | --- |
| `iem-dspd/` | Audio daemon |
| `iem-ui/` | Control panel |
| `iem-common/` | Config format and control protocol |
| `iem-tracker.py` | Webcam head tracker |
| `website/` | Website and guide |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems as described in [SECURITY.md](SECURITY.md).

MIT licensed. An independent project, not affiliated with KZ.
