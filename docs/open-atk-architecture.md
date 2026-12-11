# open-atk — Rust architecture and dependencies

## Toolchain and Cargo dependencies

Use one Cargo package, `open-atk`, with a binary and library modules. Start with Rust edition 2024 and `rust-version = "1.89"` to use standard-library file locking, and validate that floor against the resolved dependency tree in CI. Commit `Cargo.lock` for reproducible binary builds. The table lists every planned direct dependency; versions are Cargo requirements, not exact pins. Record transitive dependency versions and licenses from the lockfile once the package exists.

| Dependency | Version requirement and features | Use |
|---|---|---|
| `ratatui` | `0.30.2`, `default-features = false`, `features = ["crossterm_0_29", "unstable-rendered-line-info"]` | Terminal layouts, widgets, Crossterm backend, wrapped-line scrolling and `TestBackend` |
| `crossterm` | `0.29` | Terminal events, raw mode and alternate screen |
| `hidapi` | `2.6.7`, `default-features = false`, `features = ["linux-native"]`; Linux target dependency | Enumerate and open configuration HID interfaces; implement report I/O via hidraw |
| `clap` | `4.6`, `features = ["derive"]` | CLI parsing and help |
| `serde` | `1`, `features = ["derive"]` | Typed profile, configuration and CLI schemas |
| `serde_json` | `1` | Versioned JSON and machine-readable output |
| `thiserror` | `2` | Typed transport, validation, storage and verification errors |
| `directories` | `6` | XDG-aware config and data locations |
| `tempfile` | `3` | Atomic local file replacement and isolated test paths |
| `tracing` | `0.1` | Structured diagnostics without writing to the TUI screen |
| `tracing-subscriber` | `0.3`, `features = ["env-filter"]` | Configurable log filtering and output |
| `proptest` | `1.12`, dev only | Codec invariants, invalid reports, and bounded validation |

`hidapi`'s selected Linux backend uses the system udev library; document the distro's udev development package and `pkg-config` for source builds. The release host must satisfy the resulting runtime library requirements. Use standard-library threads, `mpsc`, file locking, timeouts, collections, and tests. No async runtime, database, network client, special test runner, or additional workspace crates are planned.

No firmware crypto, global recording, or alternate transport dependency is selected. Pick one only if the exact protocol or capture requirements justify it, document the choice and get approval first. Do not implement custom cryptography.

## Source layout

```text
Cargo.toml
Cargo.lock
LICENSE
README.md
src/
  main.rs          # arguments, output, dispatch and exit status
  lib.rs           # shared entry points
  cli.rs           # headless commands and machine-readable output
  app.rs           # shared device operations, validation and apply coordination
  model.rs         # settings, capabilities, device identity and errors
  store.rs         # local profiles, backups and app preferences
  transport.rs     # interface discovery, HID transport and device worker
  protocol/
    mod.rs         # protocol selection and report exchange contracts
    x1_v2.rs       # confirmed X1 V2 selectors, fields and write plans
  tui/
    mod.rs         # terminal lifetime, events, navigation and worker results
    views.rs       # layouts and settings rendering; split only as needed
tests/
  fixtures/        # redacted golden reports, capability and profile samples
  hardware.rs      # explicitly selected hardware verification tests
docs/
  protocol.md
  compatibility.md
  hardware-testing.md
contrib/udev/
  70-open-atk.rules
```

Default CLI commands and TUI actions call the same application operations. Keep field codecs and write planning pure so fixtures can cover them. The protocol depends on a small report transport interface with a real HID implementation and a deterministic fake. No plugin system is needed for one product family.

## Discovery, capabilities and transport

- Match a verified vendor/product, interface or usage collection, and read identity before enabling writes. Re-enumerate on reconnect; never assume a HID path is stable. A new firmware enters discovery/read-only handling until its write capabilities are known. Maintain an explicit compatibility table with evidence per feature.
- Distinguish mouse and receiver versions, and tag each setting with its storage target and operating mode. Data types represent protocol units without floating-point rounding where the device uses discrete steps. Derive accepted ranges and sparse choices from the capability table, including mode-dependent polling limits and device memory limits.
- Expose one device session at a time through a worker thread. Use bounded command queues and bounded reads, and correlate results with the specific device session. Coalesce only background status polls; serialize explicit applies, backups and reads. An app-instance lock in a user-owned XDG location protects against another local `open-atk` writer; it cannot protect against ATK HUB.
- Accept only expected report lengths, selectors, checksums and command responses where the protocol provides them. Keep report timeouts and retry policies bounded. Retry idempotent reads after recovery. After a timed-out write, read back before retrying or deciding whether the write took effect.
- Close handles and shut down the worker on exit. Restore terminal state on errors. Keep diagnostics off the alternate screen and redact identifying information by default.

## Configurations, backups and apply

1. Start with a verified snapshot for the selected device. Track the baseline and user draft separately. Validate both the requested values and the resulting configuration, including cross-field rules such as the active stage, button assignments and macro references.
2. Lock the local writer and refresh relevant device blocks immediately before applying. Compare the user's baseline against the current values for fields they edited. If a changed field has diverged, present a conflict. Build updates from the live blocks and preserve all unrelated bytes, checksums and settings. Do not use any command to write beyond verified fields.
3. Save a versioned recovery snapshot before mutation. Group fields that share a report/block and order dependencies, such as macro creation before assigning a button to it. Write only changed blocks. After each write, read it back; where the device normalizes a value, compare to the documented normalized form. Only mark an operation as complete after all expected values are verified.
4. On failure, stop the sequence, re-read what is reachable and report verified, failed and uncertain blocks. If a reversible rollback is offered, restore only known changed fields under a fresh identity and conflict check; never restore unknown raw memory automatically. Device writes spanning multiple blocks are not assumed atomic.
5. Store local profiles as versioned JSON with model family, capability information and settings. Validate lengths, supported schema versions, units, allowed values and assignment references on import. Exports distinguish device values from app-only metadata. Backups include restoration scope, transport and firmware compatibility and are written atomically. A restore uses the normal validated apply path and requires a compatible connected device.

Diagnostics emit a human-readable report or JSON with tool version, hardware IDs, interface match, capability and firmware status, and a concise error chain. Captured raw reports are opt-in and saved locally. No telemetry or automatic upload is part of the application.
