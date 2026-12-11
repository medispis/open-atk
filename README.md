<p align="center">
  <img src="docs/images/console-mark.svg" alt="open-atk — local device console for the ATK X1 Ultra Max 2.0" width="920">
</p>

<p align="center">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-42c7d9?style=flat-square"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-1.89%2B-b0bfd0?style=flat-square&logo=rust&logoColor=white">
  <img alt="Linux" src="https://img.shields.io/badge/platform-Linux-202836?style=flat-square&logo=linux&logoColor=white">
</p>

**A local Rust TUI for configuring the ATK X1 Ultra Max 2.0 on Linux.**

No browser, account, or background service. Connect through the Compx 8K Nano receiver, inspect the settings, make a change, and read it back from the mouse.

> Independent community project. Not affiliated with ATK or Compx.

## About the code

Most of the code in this repository was written with AI coding tools. I use them to speed up implementation, not to decide what is correct: protocol changes are checked against my X1 Ultra Max 2.0, and the test suite covers protocol codecs and TUI workflows. I call out the remaining hardware checks below; button-triggered macro and shortcut behavior still needs a physical test.

## What the interface looks like

Captured from `open-atk --demo`. Demo data is simulated; the layout and controls are the real TUI.

<p align="center">
  <img src="docs/images/tui-overview.png" alt="Overview tab showing battery, active DPI, polling rate and receiver" width="900">
</p>

| DPI stages | Sensor settings |
|---|---|
| <img src="docs/images/tui-dpi.png" alt="DPI tab with stages, separate axes and color swatches" width="560"> | <img src="docs/images/tui-sensor.png" alt="Sensor tab with polling, debounce, sleep and sensor controls" width="560"> |

| Button mappings | Macro slots | Profiles |
|---|---|---|
| <img src="docs/images/tui-buttons.png" alt="Six button mappings" width="370"> | <img src="docs/images/tui-macro.png" alt="Onboard macro slot list" width="370"> | <img src="docs/images/tui-profiles.png" alt="Onboard profile and long-range controls" width="370"> |

| Before a write | Editing a macro action |
|---|---|
| <img src="docs/images/tui-review.png" alt="Review dialog before applying a setting change" width="560"> | <img src="docs/images/tui-macro-editor.png" alt="Inline macro action editor with a key press and delay" width="560"> |

## Supported device

The verified target is the **ATK X1 Ultra Max 2.0** (mouse ID `01 20 34`) through the **Compx Wireless mouse 8k NANO dongle-L** (`373b:11fe`, interface `01`). This receiver is 2.4 GHz. ATK HUB identifies it as having no receiver lighting.

The connected device and receiver firmware reported `03.03` and `03.01`. Other revisions are read-only until their settings and write behavior are checked. The application reads battery and firmware, DPI stages and colors, polling, button mappings, profile, and sensor controls. It can change these verified device settings:

- DPI stage count, active stage, independent X/Y DPI, and stage color.
- Polling rate: 125, 250, 500, 1000, 2000, 4000, or 8000 Hz.
- Debounce, sleep timeout and sensor sleep, sensor mode, Motion Sync, angle snapping, ripple control, rotation, and DPI indicator.
- Six button assignments: mouse actions, DPI and scroll actions, keyboard shortcuts, media keys, and onboard macro slots.
- Four onboard profiles and long-range receiver mode.
- Onboard macro contents, up to 70 actions per slot. The TUI edits individual actions or imports and exports JSON.

Lift-off distance is shown as a raw device code. Its meaning has not been verified, so it is read-only. Macro and shortcut assignments have been read back from hardware. Their actual behavior still needs a physical button-press test.

Wired configuration, Bluetooth, receiver pairing, factory reset, and firmware updates are not implemented. Firmware updates are out of scope until the image format and recovery procedure are known.

## Build and run

Requirements: Rust 1.89 or newer, `pkg-config`, and the system udev development library.

| Distribution | Package |
|---|---|
| Debian / Ubuntu | `libudev-dev` |
| Fedora | `systemd-devel` |
| Arch Linux | `systemd-libs` |

Build a release binary and install it to `~/.cargo/bin`:

```sh
cargo build --locked --release
cargo install --path . --locked
```

Or run from the project directory without installing:

```sh
cargo run --locked -- --demo
cargo run --locked -- devices
cargo run --locked -- status
cargo run --locked -- status --json
cargo run --locked
```

`--demo` is safe to use without a mouse. It simulates setting changes and macro editing in memory. Commands that require a physical receiver refuse to write in demo mode.

### Device permissions

The included udev rule grants the logged-in desktop user access to the matching receiver interface. Install it once, then reconnect the receiver:

```sh
sudo install -m 0644 contrib/udev/70-open-atk.rules /etc/udev/rules.d/70-open-atk.rules
sudo udevadm control --reload-rules
```

No root access is required to run the application. If multiple supported receivers are connected, use `open-atk devices` and select one with `--device <hidraw-path>`.

## Using the TUI

The six tabs keep related controls together:

| Tab | Contents |
|---|---|
| **Overview** | Battery, active DPI, polling, profile, and device identity |
| **DPI** | Active stage, stage count, X/Y values, colors, indicator |
| **Sensor** | Polling, debounce, sensor mode, sleep and sensor filters |
| **Buttons** | Mouse actions, shortcuts, media keys, macro assignments |
| **Macros** | Read slots, edit actions, import/export JSON, clear |
| **Profiles** | Switch onboard profile, long-range mode, presets, recovery |

Use `1`–`6` or `Tab` / arrow keys to navigate, `↑` / `↓` to select, and `Enter` to edit. Changes open a review dialog before they reach the device. Press `a` to apply or `Esc` to cancel. `?` shows the key guide, `d` lists connected receivers, and `r` refreshes the device. Press `q` to quit.

The TUI also accepts normal `set` options through `:` for a quick batch change. For example, enter `--dpi-stage 2 --dpi 800x850 --color 20C0FF`, then review and apply.

## CLI examples

```sh
# Select a stage and polling rate
open-atk set --stage 2 --polling 1000

# Set independent X/Y DPI and color on stage 2
open-atk set --dpi-stage 2 --dpi 800x850 --color 20C0FF

# Change sensor settings
open-atk set --debounce 2 --sleep 300 --sensor-mode competitive --motion-sync off

# Remap the bottom button to Ctrl+F12 (keyboard HID usage 0x45)
open-atk set --button bottom --key 0x45 --modifiers 1

# Switch onboard profile or wireless range mode
open-atk set --profile 2
open-atk set --long-range on
```

`open-atk status --json` is suitable for scripts. CLI `set` commands write immediately; use the TUI when you want to review the change first. Run `open-atk set --help` for the full option list.

### Macros

Macro slots hold up to 70 press/release actions. A sequence must release every key or button it presses.

```sh
open-atk macro show 1
open-atk macro write 1 steps.json
open-atk macro clear 1
open-atk set --button bottom --macro-slot 1 --macro-repeat once
```

The repeat mode can be `once`, `hold`, or `toggle`. Unassign the macro before editing its slot. A macro file is a JSON array:

```json
[
  {"action":"key_down", "usage":4, "delay_ms":10},
  {"action":"key_up",   "usage":4, "delay_ms":10}
]
```

`usage` is a HID usage. `4` is the A key. Modifier actions take one modifier bit as the usage; mouse actions take a mouse button bit.

### Presets and recovery

A preset contains DPI and sensor settings. It does not contain button assignments, macros, or onboard profile names.

```sh
open-atk preset export > my-profile.json
open-atk preset import my-profile.json            # validate and preview; no write
open-atk preset import my-profile.json --apply    # write immediately; recovery is saved
```

Before every change, `open-atk` saves a recovery JSON file under `$XDG_DATA_HOME/open-atk` (normally `~/.local/share/open-atk`). The TUI offers **Restore last change**. The CLI accepts the recovery file directly:

```sh
open-atk restore ~/.local/share/open-atk/recovery-....json
```

Restore checks the target mouse, active profile, and current values. It stops rather than overwriting a value that has changed since the backup.

Close ATK HUB before writing settings. It can otherwise update the same mouse at the same time.

## Troubleshooting

| Symptom | What to try |
|---|---|
| `no supported receiver found` | Check that the 8K Nano receiver is connected. Other receiver IDs are not supported yet. |
| `permission denied` | Install the udev rule above, reconnect the receiver, then start a new session if your desktop does not grant access immediately. |
| `receiver did not answer` | Wake the mouse, check its wireless connection, and press `r`. Reads do not send settings writes. |
| `writes are not verified for this mouse and firmware` | This revision is read-only. Check the compatibility notes in [`docs/protocol.md`](docs/protocol.md); do not force a write. |
| `settings changed since the last read` | Refresh, review the current values, then re-enter the change. Another utility may have written to the mouse. |

## How writes are handled

`open-atk` matches the receiver interface and mouse identity, reads the current value, preserves unknown fields, writes only changed blocks, and checks the result by reading the device again. It writes only to the verified X1 Ultra Max 2.0 and receiver firmware combination described above. A timeout is reported as uncertain; the application does not resend a write blindly.

See [the protocol and hardware notes](docs/protocol.md) for what has been measured, [the architecture](docs/open-atk-architecture.md), and the [verification plan](docs/open-atk-verification.md).

## Development

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo build --locked --release
```

Hardware writes are not part of automated tests. Keep captures and device serial numbers out of commits. Contributor guidance is in [AGENTS.md](AGENTS.md).

## License

MIT. See [LICENSE](LICENSE).
