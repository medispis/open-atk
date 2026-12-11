# ATK X1 2.0 receiver notes

The first target enumerates as `373b:11fe`, USB device revision `0301`, Compx Wireless mouse 8k NANO dongle-L. The mouse reports ID bytes `01 20 34` and version bytes `03 03`; the receiver reports version bytes `03 01`. Writes require matching identities and versions. ATK HUB identifies CID `01` / MID `20` as the **ATK X1 Ultra Max 2.0** with the PAW3950Ultra sensor. This Nano receiver has no receiver RGB.

The configuration collection is on interface `01`, usage page `0xff02`, usage `0x02`. It declares 16 payload bytes in each direction on report `0x08`, for 17 bytes including the report ID. The other interfaces were observed to be a mouse and keyboard and are not opened.

| Read command | Verified reply |
|---|---|
| `04` | Payload carries battery percent, charging flag and big-endian millivolts; the reply length field is `02` |
| `10` | Three mouse identity bytes |
| `12` | Two mouse version bytes |
| `1d` | Two receiver version bytes |
| `0e` and `17` | Onboard profile index and long-range wireless mode |
| `08`, address `00`, length `06` | Polling code, stage count and zero-based active stage as value/check byte pairs |
| `08`, addresses `0c` onward, length `08` | DPI values, two stages per block |
| `08`, addresses `2c` onward, length `08` | RGB colors, two stages per block |
| `08`, address `a9`, length `0a` | Debounce, Motion Sync, sleep time, angle snapping, ripple control |
| `08`, address `b5`, length `06` | Sensor sleep flag and time, and sensor mode |
| `08`, addresses `4c`, `60`–`74`, and `bd` | DPI indicator, six button functions, and sensor rotation |
| `08`, address `300` onward | Macro storage; each slot uses 384 bytes, with a step count at offset 31 |

Target replies have the same selector as the request and a wrapping byte sum of `0x55`. The PAW3950Ultra uses 10 DPI steps up to 10,000, 50 DPI steps through 30,000, and 100 DPI steps through 42,000. The legacy 50-DPI decoder reported values too high for ordinary DPI stages on this mouse. The lift-off register returned `06`; the distance associated with that code is not verified.

## Verified write

The target accepted output report command `07` at address `00`, length `06`. A hardware probe switched the receiver from 1000 Hz/stage 2 to 500 Hz/stage 1, then restored the original values. The change was visible after reopening the HID handle. The first read after the restore still showed the old values; a later read confirmed the restore. The application sends a write once, allows time for readback, and checks all ten bytes of the general settings block. It writes only the first six bytes and preserves the stage count and any untouched fields.

The release binary also completed the same change and restore on the connected receiver. An independent `status` call matched each result, the recovery snapshot contained the original settings, and reapplying those settings reported no change.

Further hardware checks applied and restored independent X/Y DPI, color, stage count, all seven polling rates, debounce, sleep, sensor mode, Motion Sync, angle snapping, ripple control, signed rotation, DPI indicator, and a bottom-button DPI action. Profile and long-range selection use commands `0f` and `16`; all four profiles and the long-range toggle were verified by readback and restoration. Macro write, clear, assignment, and restoration passed by readback. A physical button-press test is still needed for playback.

The release binary also verified storage and restoration of a modified keyboard shortcut and a media binding through the bottom button. A portable preset changed the first two DPI stages together, and recovery restored both. Preset preview was verified to leave the device and recovery directory unchanged.

References: [ATK HUB v3.2.35 device asset](https://bpcdn.atkgear.com/hub-v3/production/3.2.35/static/filter-DOQUz8X9.js), [CK HUB](https://github.com/Schacher/CK-HUB), [madr](https://github.com/dkbednarczyk/madr), and [libatk-rs](https://github.com/cyberphantom52/libatk-rs).
