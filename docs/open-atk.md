# open-atk — product and implementation plan

## Goal

Build a new, unofficial, MIT-licensed Rust application for Linux that configures the ATK Blazing Sky X1 2.0 from the terminal. Match the device features ATK HUB actually exposes for the user's mouse, receiver, and firmware. Support the full set of verified device settings, including button assignment and onboard macros. The application also provides local profiles, diagnostics, and a scriptable CLI. Pointer control and desktop-wide input automation are outside the scope.

The attached receiver enumerates as `373b:11fe`, “Compx Wireless mouse 8k NANO dongle-L.” This is the first target. The USB identity identifies the receiver, so it does not by itself establish the mouse SKU, hardware revision, firmware, or HID command interface. Confirm those before enabling writes. Inventory wired mode once the user plugs in a data cable. Add Bluetooth only if the exact unit supports it and exposes a configuration transport. Publish support per device, firmware, and connection mode.

## Feature inventory

Build a parity ledger from a real ATK HUB session on the target unit. For every control, record its label, allowed values and units, required mode, dependencies, storage location, and the evidence for reading, applying, and restoring it. The list below is the starting inventory. Vendor controls that are absent on the target do not become requirements; controls discovered on the target are added.

| Area | Controls to inventory and implement when present |
|---|---|
| Device | Mouse and receiver identity and firmware, connection status, battery percentage and charging, refresh, reconnect |
| DPI | Stage count and active stage, linked or independent X/Y DPI, per-stage colors, dynamic DPI curve and presets |
| Performance | Polling rate per connection, sensor performance modes, lift-off distance, Motion Sync, angle snapping, ripple control, glass mode, sensor rotation and offset |
| Power and lighting | Debounce, scroll delay, sleep timer, long-range mode, DPI indicator, receiver lighting and battery-warning modes |
| Buttons | Every physical button and supported scroll direction; device-supported mouse, DPI, profile, keyboard, media and macro actions; restore defaults; preserve at least one primary-click assignment |
| Macros | Edit and reorder steps and delays, choose supported repeat modes, name and assign macros, report device memory limits; preview the sequence in the TUI. Inventory ATK HUB's recorder and implement recording within the focused TUI where possible. If the required capture cannot be represented by terminal events, scope and approve a Linux capture backend before adding it. |
| Profiles | Discover actual onboard slot count, select and edit slots when supported; name, duplicate, import/export and reset local profiles. Mark app-only names and slots explicitly if the device does not store them. |
| Maintenance | Configuration backup and restore, receiver pairing, factory reset, and mouse/receiver firmware update. Verify separately from settings writes. |

Firmware updates require known device/receiver bootloader identities, a verified vendor image format and authenticity mechanism, a supported update sequence, and tested recovery on suitable hardware. Pairing and factory reset require documented recovery and physical verification. Until those gates are met, show the feature's status and direct the user to ATK HUB for that operation. Do not claim full parity while any target feature is outstanding.

## User experience

- Start with a device picker when several compatible units are present. Show model, connection, battery, firmware and connection state in the header. Distinguish an unplugged receiver, a sleeping mouse, missing permissions, and an unsupported interface when the transport permits that distinction.
- Use tabs for Overview, DPI, Performance, Buttons, Macros, Power, Profiles and Maintenance. Give each control its current value, units, and any constraint relevant to the selected connection. `Tab`/`Shift+Tab` move between sections, arrows navigate fields, `Enter` edits, `Ctrl+S` applies, `r` refreshes, `?` opens help, and `q` quits. Confirm before quitting with pending edits.
- Keep pending edits separate from the last verified device state. Show a review of pending changes before applying and report verified, failed, and uncertain writes. Preserve drafts after unplugging; require a fresh read and resolve conflicts before resuming.
- Show unsupported, unverified, temporarily unavailable, and app-only settings as distinct states. A local preview or profile edit must never look like a device change.
- Support a compact terminal layout, keyboard-only navigation, readable labels without color, and a terminal-independent CLI. Provide a `--demo` session with a clearly labeled fake device that never opens HID.
- CLI baseline: `open-atk` opens the TUI; `devices`, `status`, `get`, `set`, `profile export`, `profile import`, `backup`, `restore`, and `diagnostics` share the same validation and transport. Provide `--device` for selection and `--json` for scriptable results. Imports show a preview by default; `--apply` is required to send changes. Ambiguous devices and validation, permission, and communication errors return nonzero exit codes. Maintenance requires a dedicated command and confirmation when implemented.

## Milestones and completion gates

1. **Scaffold and inventory.** Start a fresh Cargo package, select the MIT license, set up Linux checks, and implement fixture-backed `--demo`. With the actual mouse awake and asleep, record USB/HID identities for the receiver and wired modes, firmware versions, and the ATK HUB feature inventory. Identify the configuration collection with descriptor evidence and read-only probes.
2. **Read-only release.** Real device discovery, permissions diagnostics, identity, battery, firmware and setting reads; verify displayed values against ATK HUB. Deliver Debian/Fedora/Arch setup instructions as relevant and a udev rule limited to verified IDs/interfaces. Prove disconnected, sleeping and denied-access behavior. No device writes are enabled at this gate.
3. **Core configuration release.** DPI, polling, performance, power and lighting as each is verified. Complete explicit Apply, readback, conflict handling and backup of supported logical settings. Test change/read/reconnect/restore for every writable field and confirm other settings survive the operation.
4. **Button, macro and profile release.** Map device actions and memory limits. Verify each encoded action on hardware, verify restore/default behavior, preserve a primary click, and test profiles across reboot or reconnect as appropriate. Record which settings belong to the mouse, receiver or app.
5. **Maintenance and parity release.** Verify pairing, reset and updates with the recovery gates above. Complete the parity ledger per transport, run the regression matrix, and package a Linux release. Publishing is a separate approval. If any target feature cannot be verified, release with that gap explicitly documented instead of labeling it full parity.

## References and evidence

- [CK HUB](https://github.com/Schacher/CK-HUB) (MIT): X1 V2 precedent. Its README reports verified reads for some settings on `373b:11d9`. Several controls are app-only and its reported write evidence includes a sibling device. Its receiver PID differs from the attached `373b:11fe`.
- [madr](https://github.com/dkbednarczyk/madr) (Apache-2.0): ATK/VXE packet and settings reference from related hardware.
- [vxe-ctl](https://github.com/Konzumik/vxe-ctl) (MIT): Rust implementation and test ideas for the VXE/ATK family, with different reported target hardware.
- [ATK HUB](https://hub.atk.pro/): expected user-facing behavior; the exact mouse and firmware are the authority. Record source URLs, commits when used, and provenance of any copied material. Implement a fresh Rust application; retain the required notices if any reference code is later incorporated.

See `open-atk-architecture.md` for the Cargo dependency list and source design, and `open-atk-verification.md` for protocol research and release gates.
