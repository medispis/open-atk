# open-atk — protocol research and verification

## Target evidence to collect

1. Record the label/model variant and vendor-reported firmware for the mouse and receiver. Record the wired USB IDs when the user connects over a data cable. The observed `373b:11fe` receiver is the initial wireless target.
2. Enumerate HID collections, including interface numbers, report descriptors, usage pages, report IDs and sizes. Assign exactly one verified collection to device configuration, and confirm ordinary pointer input remains available. Record what occurs when the receiver is present but the mouse is asleep or disconnected.
3. Open ATK HUB on the target variant and save a local inventory of all available controls, limits and live values for each connection mode. Compare the vendor's behavior with published family references. Treat packet layouts and settings addresses from other PIDs as hypotheses.
4. With known starting settings and the vendor utility as a recovery path, capture exchanges for a read and a one-control change at a time. Compare requests and responses, note write grouping and side effects, restore the original value, and confirm persistence. Record transport, mouse and receiver firmware, command direction, changed ranges, block ownership, checksums and quirks.
5. Build redacted golden fixtures from confirmed exchanges. Label each mapping `reference only`, `read verified`, or `write and restore verified`; distinguish direct hardware evidence from simulation. Only the last status enables an ordinary write in a release build.

Protocol notes and fixtures must omit USB serials, secrets, and unrelated input events. Captures remain local unless the user approves sharing them.

## Automated checks

| Level | Required cases |
|---|---|
| Report codecs | Golden reads and writes for each verified field, signed and unsigned boundaries, endianness, malformed/truncated responses, wrong selector/report ID, invalid checksums, checked arithmetic, and borrowed or unknown bytes preserved |
| Capabilities | Exact target matching; unsupported PID/interface/firmware and connection mode; valid sparse options; units and device normalization; keyboard assignment, macro length and reference validation |
| Fake transport | Timeouts, wrong response, sleep/wake, permissions, unplug and reconnect, ambiguous devices, stale results, no-op apply, conflict detected before writes, worker serialization, partial apply and uncertain write reconciliation |
| Profiles and backups | Export/import round trip, older supported schemas, malformed input, unsupported newer versions, incompatible device and firmware, atomic replace, dry-run, confirmation, and restore with unrelated settings preserved |
| TUI and CLI | Ratatui `TestBackend` rendering at normal and small sizes; keyboard navigation, validation, help, dirty quit, failed apply, reconnect, readable status; JSON output shape, exit status, selectors, and demo isolated from hardware |
| Maintenance | Pair/reset state transitions, explicit confirmation, firmware model mismatch, authenticity rejection, power-state gates, reboot and reconnection, and simulated interruption; live tests only after recovery gates are satisfied |

Run on Linux for Rust 1.89 and stable:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo build --locked --release
```

Hardware tests must be excluded from default CI execution. An explicit device ID and opt-in are required for live tests; separate read-only and writing selections. Firmware flashing, pairing and reset are manual gates.

## Hardware acceptance matrix

| Scenario | Expected evidence |
|---|---|
| 8K Nano receiver `373b:11fe`, active | Correct matching interface; reads agree with ATK HUB, with no change to ordinary pointer input |
| Receiver present, mouse asleep/off | No cached live values presented as fresh; wake/reconnect recovers without automatic writes |
| Wired; Bluetooth if configuration transport exists | Separate identity and firmware evidence; real feature availability and allowed rates per connection |
| Missing permissions, unplugged device, multiple devices, unknown revision | Useful diagnostic, no guessed target, bounded wait, and no write to another interface |
| Each verified setting | Baseline in ATK HUB, apply in `open-atk`, verify readback and behavior, reconnect, confirm persistence where expected, restore baseline, and confirm unaffected controls |
| Buttons and macros | Verify actual emitted actions, repeat mode and timing, slot limits, reset/default action, and a primary click after changes |
| Profiles | Switch actual hardware slots where supported; verify persistence and distinguish local profiles on restart |
| Interrupted Apply | Fault-injection tests plus safe hardware disconnect at a verified reversible setting; reconnect reports what took effect without silently writing again |
| Receiver pairing, reset, firmware | Separate manual run with backups and tested recovery; verify control returns with the correct normal-mode identity and firmware state |

## Release output

- Ship the `open-atk` binary, SPDX license information and any applicable notices. Build and verify Linux x86_64 first; publish an AArch64 artifact only if it can be validated on that architecture.
- Include setup instructions, a matched udev rule for supported interfaces, keyboard/CLI usage, the compatibility ledger, and firmware/maintenance status. Explain how a user can get a local diagnostics report.
- Require a clean build and tests, a hardware sign-off for every claimed feature and supported connection, and a manual smoke test of the packaged binary under an unprivileged user. Publish only after approval.
