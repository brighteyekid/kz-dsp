# Contributing

Install the build libraries listed in the [README](README.md#install), then run the same checks as CI:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

- Code that runs on the audio thread must not allocate, lock, log or panic. `iem-dspd/tests/rt_alloc.rs` checks allocation.
- Clamp new settings in the `sanitized` methods in `iem-common/src/lib.rs`, and give them a default so older config files still load.
- `config/config.toml` must match the built-in preset. A test compares them.
- The website is plain HTML, CSS and JavaScript. Preview it with `python3 -m http.server -d website`.

[architecture.md](architecture.md) explains the design.
