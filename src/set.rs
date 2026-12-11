use clap::{Parser, ValueEnum};
use open_atk::preset::parse_color;
use open_atk::{
    Button, ButtonAction, ButtonEdit, Changes, DpiEdit, Error, MacroRepeat, SensorMode, ShortcutKey,
};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Toggle {
    On,
    Off,
}

impl From<Toggle> for bool {
    fn from(toggle: Toggle) -> Self {
        matches!(toggle, Toggle::On)
    }
}

#[derive(Parser)]
#[group(required = true, multiple = true)]
pub(crate) struct SetOptions {
    /// Select a DPI stage, starting at 1.
    #[arg(long)]
    stage: Option<u8>,
    /// Select a polling rate (125, 250, 500, 1000, 2000, 4000, 8000 Hz).
    #[arg(long, value_name = "HZ")]
    polling: Option<u16>,
    /// Select the number of enabled DPI stages (1–8).
    #[arg(long)]
    stage_count: Option<u8>,
    /// Select the stage to edit with --dpi and/or --color.
    #[arg(long)]
    dpi_stage: Option<u8>,
    /// Enter one DPI value, or independent X and Y as XxY.
    #[arg(long, value_parser = parse_dpi, requires = "dpi_stage")]
    dpi: Option<[u32; 2]>,
    /// Enter a stage color as RRGGBB.
    #[arg(long, value_parser = parse_color, requires = "dpi_stage")]
    color: Option<[u8; 3]>,
    /// Set debounce in milliseconds (0–20).
    #[arg(long)]
    debounce: Option<u8>,
    /// Set sleep time in seconds (10–1800, in steps of 10).
    #[arg(long)]
    sleep: Option<u16>,
    /// Enable or disable sensor sleep, independent of the timeout.
    #[arg(long)]
    sensor_sleep: Option<Toggle>,
    #[arg(long)]
    sensor_mode: Option<SensorMode>,
    #[arg(long)]
    motion_sync: Option<Toggle>,
    #[arg(long)]
    angle_snap: Option<Toggle>,
    #[arg(long)]
    ripple_control: Option<Toggle>,
    /// Set sensor rotation in degrees (−30 to 30; 0 disables).
    #[arg(long, allow_negative_numbers = true)]
    rotation: Option<i8>,
    /// Toggle the DPI indicator light.
    #[arg(long)]
    dpi_light: Option<Toggle>,
    /// Choose a physical button to remap.
    #[arg(long)]
    button: Option<Button>,
    /// Assign a mouse, DPI, or scrolling action.
    #[arg(long, requires = "button")]
    action: Option<ButtonAction>,
    /// Assign a saved macro slot to the selected button.
    #[arg(long, requires = "button", conflicts_with = "action")]
    macro_slot: Option<u8>,
    /// Choose macro playback mode (default: once).
    #[arg(long, requires = "macro_slot")]
    macro_repeat: Option<MacroRepeat>,
    /// Assign a keyboard HID usage (decimal or 0x-prefixed).
    #[arg(long, requires = "button", conflicts_with_all = ["action", "macro_slot", "media"], value_parser = parse_mask)]
    key: Option<u16>,
    /// Assign a consumer HID usage (decimal or 0x-prefixed).
    #[arg(long, requires = "button", conflicts_with_all = ["action", "macro_slot", "key"], value_parser = parse_mask)]
    media: Option<u16>,
    /// Modifier bitmask: Ctrl=1, Shift=2, Alt=4, Super=8, right-side bits shifted by four.
    #[arg(long, requires = "key", value_parser = parse_mask)]
    modifiers: Option<u16>,
    /// Switch onboard profile (1–4). Apply other edits separately.
    #[arg(long)]
    profile: Option<u8>,
    /// Toggle long-range wireless mode.
    #[arg(long)]
    long_range: Option<Toggle>,
}

impl SetOptions {
    pub fn changes(self) -> Result<Changes, Error> {
        if self.dpi_stage.is_some() && self.dpi.is_none() && self.color.is_none() {
            return Err(Error::InvalidEdit("--dpi-stage needs --dpi or --color"));
        }
        let mut action = self.action.or_else(|| {
            self.macro_slot.map(|slot| ButtonAction::Macro {
                slot,
                repeat: self.macro_repeat.unwrap_or_default(),
            })
        });
        if let Some(key) = self.key {
            let usage = u8::try_from(key)
                .map_err(|_| Error::InvalidEdit("keyboard usage must fit in one byte"))?;
            let modifiers = u8::try_from(self.modifiers.unwrap_or_default())
                .map_err(|_| Error::InvalidEdit("the modifier mask must fit in one byte"))?;
            action = Some(ButtonAction::Shortcut {
                key: ShortcutKey::Keyboard(usage),
                modifiers,
            });
        } else if let Some(usage) = self.media {
            action = Some(ButtonAction::Shortcut {
                key: ShortcutKey::Media(usage),
                modifiers: 0,
            });
        }
        if self.button.is_some() && action.is_none() {
            return Err(Error::InvalidEdit(
                "--button needs --action, --macro-slot, --key, or --media",
            ));
        }
        Ok(Changes {
            polling_hz: self.polling,
            active_stage: self.stage,
            stage_count: self.stage_count,
            dpi: self.dpi_stage.map(|stage| DpiEdit {
                stage,
                values: self.dpi,
                color: self.color,
            }),
            debounce_ms: self.debounce,
            sleep_seconds: self.sleep,
            sensor_sleep_enabled: self.sensor_sleep.map(bool::from),
            sensor_mode: self.sensor_mode,
            motion_sync: self.motion_sync.map(bool::from),
            angle_snap: self.angle_snap.map(bool::from),
            ripple_control: self.ripple_control.map(bool::from),
            rotation: self.rotation,
            dpi_light: self.dpi_light.map(bool::from),
            button: self
                .button
                .zip(action)
                .map(|(button, action)| ButtonEdit { button, action }),
            profile: self.profile,
            long_range: self.long_range.map(bool::from),
        })
    }
}

fn parse_mask(value: &str) -> Result<u16, &'static str> {
    let parsed = match value.strip_prefix("0x") {
        Some(hex) => u16::from_str_radix(hex, 16),
        None => value.parse(),
    };
    parsed.map_err(|_| "expected a decimal or 0x-prefixed number")
}

fn parse_dpi(value: &str) -> Result<[u32; 2], &'static str> {
    let (x, y) = value.split_once('x').unwrap_or((value, value));
    let parse = |axis: &str| axis.parse::<u32>().map_err(|_| "expected DPI as N or XxY");
    Ok([parse(x)?, parse(y)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_same_settings_options_in_both_entry_points() {
        let changes = SetOptions::try_parse_from([
            "set",
            "--dpi-stage",
            "2",
            "--dpi",
            "800x850",
            "--color",
            "20C0FF",
            "--sensor-sleep",
            "off",
            "--rotation",
            "-2",
        ])
        .unwrap()
        .changes()
        .unwrap();
        assert_eq!(
            changes.dpi,
            Some(DpiEdit {
                stage: 2,
                values: Some([800, 850]),
                color: Some([0x20, 0xc0, 0xff])
            })
        );
        assert_eq!(changes.rotation, Some(-2));
        assert_eq!(changes.sensor_sleep_enabled, Some(false));
    }
}
