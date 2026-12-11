# open-atk

An unofficial Linux terminal utility for the ATK Blazing Sky X1 2.0 mouse, written in Rust.

`open-atk` supports the **ATK X1 Ultra Max 2.0** through the Compx 8K Nano receiver `373b:11fe`, interface `01`. It reads battery and both firmware versions. On the verified hardware and firmware, it changes:

- Active DPI stage, stage count, independent X/Y DPI, per-stage colors, and polling rate.
- Debounce, sleep, sensor mode, Motion Sync, angle snapping, ripple control, rotation, and the DPI indicator toggle. Lift-off is currently read-only and reported as a device code.
- The six physical buttons' mouse, DPI, scrolling, keyboard, media, and macro assignments; four onboard profiles; and long-range wireless mode.

The CLI can read, write, and clear unassigned onboard macro slots and export or import DPI and sensor presets. Shortcut and macro key delivery still needs a physical button-press test. Wired mode, pairing, factory reset, and firmware updates are not implemented. ATK HUB identifies this Nano receiver as having no receiver RGB.

## Build and run

Install Rust 1.89 or newer and the system udev development files and `pkg-config`. On Debian/Ubuntu the development package is `libudev-dev`; on Fedora it is `systemd-devel`; on Arch the files are included in `systemd-libs`.

```sh
cargo build --locked
cargo run --locked -- --demo
cargo run --locked -- devices
cargo run --locked -- status
cargo run --locked -- status --json
cargo run --locked -- --device /dev/hidraw3 status
cargo run --locked -- set --stage 2 --polling 1000
cargo run --locked -- set --dpi-stage 2 --dpi 800x850 --color 20C0FF
cargo run --locked -- set --profile 2
cargo run --locked -- set --button bottom --key 0x73 --modifiers 1
cargo run --locked
```

In the TUI, use `Tab` or the left/right arrows to change sections, up/down to scroll, `r` to refresh, and `q` to quit. Wake the mouse and refresh if the receiver times out. Use the `devices` output to find your current path; `/dev/hidraw3` is an example.

In **Controls**, use `[` and `]` to select a DPI stage and `-` or `+` to switch polling rates. Press `Ctrl+S` to review changes, then `Enter` to apply or `Esc` to cancel. For other settings, press `:` and enter the same arguments as `set`, for example `--dpi-stage 2 --dpi 800x850`. Press `Enter` once to review and again to apply. Enter `--help` to see the available options. Demo changes stay in memory.

Close ATK HUB before applying changes. Each write saves a recovery JSON file in `$XDG_DATA_HOME/open-atk` (default: `~/.local/share/open-atk`). `open-atk restore <file>` restores the edited settings if the device, profile, and values still match the recorded change. It also handles a partially applied write. For the older recovery files that only record stage and rate, pass the saved values to `set` manually.

### Macro slots

Use `open-atk macro show 1` to export the steps of slot 1, `open-atk macro write 1 steps.json` to write the steps, or `open-atk macro clear 1` to clear the slot. To bind a populated slot, use `open-atk set --button bottom --macro-slot 1 --macro-repeat once` (also `hold` or `toggle`). Unassign a macro from its button before editing that slot. The JSON is an array of HID actions, for example a press and release of the A key:

```json
[
  {"action": "key_down", "usage": 4, "delay_ms": 10},
  {"action": "key_up", "usage": 4, "delay_ms": 10}
]
```

Modifier and mouse actions use `modifier_down`, `modifier_up`, `mouse_down`, and `mouse_up`, with a single HID modifier bit or mouse button bit for `usage`. The mouse stores up to 70 actions per supported slot.

### Portable presets

Run `open-atk preset export > my-profile.json` to save the current profile's DPI, polling, sensor, and power settings. Run `open-atk preset import my-profile.json` to check the file against the active onboard profile. Add `--apply` to perform the write. Presets do not copy button assignments or macro slots.

If opening the receiver returns permission denied, install the included udev rule for the local desktop session and reconnect the receiver:

```sh
sudo install -m 0644 contrib/udev/70-open-atk.rules /etc/udev/rules.d/70-open-atk.rules
sudo udevadm control --reload-rules
```

## Development

- [Product and implementation plan](docs/open-atk.md)
- [Architecture and planned dependencies](docs/open-atk-architecture.md)
- [Verification and release plan](docs/open-atk-verification.md)
- [Protocol and hardware observations](docs/protocol.md)

Licensed under the [MIT License](LICENSE).
