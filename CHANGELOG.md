# Changelog

## 1.2.1

- Fixed the control panel not opening on Wayland, which broke in 1.2.0.
- The control panel has a proper title bar on GNOME.

## 1.2.0

- Fixed dropouts with browsers: the default `quantum` is now 1024 instead of 256. If your config file still says 256, change it and restart the daemon.
- Speaker movement stays as smooth as before at any block size.
- Updated every dependency, including the control panel's UI library. Building now needs Rust 1.95 or later.
- The control panel always uses its dark theme, and its window is tall enough for all controls.

## 1.1.1

- A second copy of the daemon now refuses to start. It used to take over the control socket and add a duplicate output device.
- The website has a new playable demo with audible sound, movable speakers and a live equalizer.

## 1.1.0

### Fixed

- The daemon now plays processed audio into your output device. 1.0 had no output.
- Changes made in the control panel now reach the daemon.
- The project builds again: the default preset was missing `head_yaw_deg`.
- Settings changes and head tracking no longer reset the filters, which clicked.
- Selecting BS2B in the control panel now turns it on.
- Control panel layout: overlapping controls, clipped labels, and a frequency axis that is now logarithmic.

### Changed

- The control socket moved from `/tmp` to `$XDG_RUNTIME_DIR` and only your user can open it. Install the service file together with the binaries.
- `crossfeed.enabled` is ignored. `spatial.mode` selects the effect.
- Out-of-range settings are clamped. Config files with misspelled settings are rejected and backed up.
- The output is limited to +12 dBFS.

### Added

- Tests, continuous integration, a new website and guide.

## 1.0

First version.
