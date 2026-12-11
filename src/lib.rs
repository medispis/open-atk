pub mod macros;
pub mod preset;
pub mod transport;

mod protocol;
mod shortcut;
mod store;

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Receiver {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usb_revision: u16,
    pub interface: i32,
    #[serde(skip)]
    serial: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct MouseIdentity {
    pub cid_mid: [u8; 3],
    pub version: [u8; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub polling_hz: Option<u16>,
    pub active_stage: Option<u8>,
    pub stage_count: Option<u8>,
    pub dpi: Option<DpiEdit>,
    pub debounce_ms: Option<u8>,
    pub sleep_seconds: Option<u16>,
    pub sensor_sleep_enabled: Option<bool>,
    pub sensor_mode: Option<SensorMode>,
    pub motion_sync: Option<bool>,
    pub angle_snap: Option<bool>,
    pub ripple_control: Option<bool>,
    pub rotation: Option<i8>,
    pub dpi_light: Option<bool>,
    pub button: Option<ButtonEdit>,
    pub profile: Option<u8>,
    pub long_range: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpiEdit {
    pub stage: u8,
    pub values: Option<[u32; 2]>,
    pub color: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonEdit {
    pub button: Button,
    pub action: ButtonAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    Disabled,
    Left,
    Right,
    Middle,
    Back,
    Forward,
    DpiCycle,
    DpiUp,
    DpiDown,
    ScrollUp,
    ScrollDown,
    #[value(skip)]
    Macro {
        slot: u8,
        repeat: MacroRepeat,
    },
    #[value(skip)]
    Shortcut {
        key: ShortcutKey,
        modifiers: u8,
    },
    #[value(skip)]
    Other([u8; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutKey {
    Keyboard(u8),
    Media(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum MacroRepeat {
    #[default]
    Once,
    Hold,
    Toggle,
}

pub const WRITABLE_RATES: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

#[derive(Debug, Serialize)]
pub struct ApplyOutcome {
    pub changed: bool,
    pub backup: Option<PathBuf>,
    pub polling_hz: Option<u16>,
    pub active_stage: Option<u8>,
    pub verified_blocks: Vec<u16>,
    pub profile: Option<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub millivolts: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DpiStage {
    pub x: u32,
    pub y: u32,
    pub color: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum SensorMode {
    Basic,
    Competitive,
    CompetitiveMax,
    #[value(skip)]
    Unknown(u8),
}

#[derive(Clone, Debug, Serialize)]
pub struct Settings {
    pub polling_hz: Option<u16>,
    /// One-based stage number, as shown in the TUI.
    pub active_stage: u8,
    pub dpi_stages: Vec<DpiStage>,
    pub debounce_ms: u8,
    pub sleep_seconds: u16,
    pub sensor_sleep_enabled: Option<bool>,
    pub sensor_mode: SensorMode,
    pub motion_sync: Option<bool>,
    pub angle_snap: Option<bool>,
    pub ripple_control: Option<bool>,
    pub lift_off_code: Option<u8>,
    pub rotation: Option<i8>,
    pub dpi_light: Option<bool>,
    /// Left, right, wheel click, back, forward, bottom.
    pub buttons: Option<[ButtonAction; 6]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub demo: bool,
    pub receiver: Receiver,
    pub battery: Battery,
    pub identity: Option<MouseIdentity>,
    pub receiver_version: Option<[u8; 2]>,
    pub profile: Option<u8>,
    pub long_range: Option<bool>,
    pub can_write: bool,
    pub settings: Option<Settings>,
    pub settings_error: Option<String>,
    #[serde(skip)]
    registers: BTreeMap<u16, Vec<u8>>,
}

impl Snapshot {
    pub fn demo() -> Self {
        Self {
            demo: true,
            receiver: Receiver {
                path: "demo".into(),
                vendor_id: 0x373b,
                product_id: 0x11fe,
                usb_revision: 0x0301,
                interface: 1,
                serial: None,
            },
            battery: Battery {
                percent: 73,
                charging: false,
                millivolts: 3930,
            },
            identity: None,
            receiver_version: None,
            profile: Some(1),
            long_range: Some(false),
            can_write: false,
            settings: Some(Settings {
                polling_hz: Some(1000),
                active_stage: 2,
                dpi_stages: [(800, "#FF0000"), (1600, "#00FF00"), (3200, "#0000FF")]
                    .into_iter()
                    .map(|(dpi, color)| DpiStage {
                        x: dpi,
                        y: dpi,
                        color: color.into(),
                    })
                    .collect(),
                debounce_ms: 1,
                sleep_seconds: 60,
                sensor_sleep_enabled: Some(false),
                sensor_mode: SensorMode::Basic,
                motion_sync: Some(true),
                angle_snap: Some(false),
                ripple_control: Some(false),
                lift_off_code: Some(6),
                rotation: Some(0),
                dpi_light: Some(true),
                buttons: Some([
                    ButtonAction::Left,
                    ButtonAction::Right,
                    ButtonAction::Middle,
                    ButtonAction::Back,
                    ButtonAction::Forward,
                    ButtonAction::DpiCycle,
                ]),
            }),
            settings_error: None,
            registers: BTreeMap::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HID enumeration failed: {0}")]
    Enumeration(hidapi::HidError),
    #[error("no supported 373b:11fe receiver found")]
    NoReceiver,
    #[error("no supported receiver at {0}")]
    UnknownPath(String),
    #[error("multiple receivers found; use --device with one of: {0}")]
    MultipleReceivers(String),
    #[error("could not open {path}: {source}")]
    Open {
        path: String,
        #[source]
        source: hidapi::HidError,
    },
    #[error("HID exchange failed: {0}")]
    Hid(#[from] hidapi::HidError),
    #[error("receiver did not answer {0}; wake the mouse and refresh")]
    Timeout(&'static str),
    #[error("invalid receiver data: {0}")]
    Invalid(&'static str),
    #[error("settings writes are not verified for this mouse and firmware")]
    UnsupportedWrite,
    #[error("device or settings changed since the last read; refresh and review your changes")]
    Conflict,
    #[error("choose one of 125, 250, 500, 1000, 2000, 4000, or 8000 Hz")]
    PollingRate,
    #[error("the current polling rate cannot be restored by open-atk")]
    UnverifiedCurrentRate,
    #[error("choose a DPI stage from 1 to {0}")]
    Stage(u8),
    #[error("{0}")]
    InvalidEdit(&'static str),
    #[error("could not save the recovery snapshot or lock the writer: {0}")]
    Storage(#[from] std::io::Error),
    #[error("{detail}; original settings saved to {}", backup.display())]
    UnverifiedWrite { detail: String, backup: PathBuf },
}
