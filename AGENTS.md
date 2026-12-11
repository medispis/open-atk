# open-atk contributor guide

`open-atk` is a Linux Rust TUI and CLI for the ATK X1 Ultra Max 2.0. Put settings in their corresponding TUI tabs, with keyboard navigation and a compact layout. Share argument parsing and device operations between the TUI and CLI.

## Code and hardware

- Use Rust 1.89 or newer and keep `Cargo.lock` current. Source builds require `libudev` development files and `pkg-config`.
- Keep packet encoding and validation in the protocol and codec modules. Keep HID discovery, communication, and verified writes in `src/transport.rs`.
- The verified target is the `373b:11fe` 8K Nano receiver on interface `01`. Check [the protocol notes](docs/protocol.md) for the mouse identity, firmware, and known capabilities. Do not copy settings mappings from related mice without verifying them on this target.
- Preserve unrelated register bytes. Save recovery data before writing, verify with an independent read, and report uncertain writes without automatically resending them. Keep HID writes out of automated tests. Ask before running destructive maintenance or firmware operations on live hardware.
- Document which controls were verified by readback and which were physically tested. Do not commit raw HID captures, recovery files, or device serial numbers.

## Checks

Run these before committing:

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo build --locked --release
```

Use `cargo run --locked -- --demo` to check the TUI without opening a device. Use `cargo run --locked -- status` for a read-only hardware check.
