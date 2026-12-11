mod set;
mod tui;

use std::{fs::File, io::Read, path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use open_atk::preset::Preset;
use open_atk::{ApplyOutcome, ButtonAction, Receiver, SensorMode, Settings, Snapshot, transport};
use set::SetOptions;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Show simulated data without opening a device.
    #[arg(long, global = true, conflicts_with = "device")]
    demo: bool,
    /// Select a configuration interface listed by `devices`.
    #[arg(long, global = true)]
    device: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List matching receiver interfaces.
    Devices {
        /// Emit JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Read battery and settings from the mouse.
    Status {
        /// Emit JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Apply and verify mouse setting changes.
    Set {
        #[command(flatten)]
        options: SetOptions,
        /// Emit JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Restore the previous values from a recovery file created by `set`.
    Restore {
        file: PathBuf,
        /// Emit JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Read or write an onboard macro slot.
    Macro {
        #[command(subcommand)]
        command: MacroCommand,
    },
    /// Export or import the DPI and sensor settings of an onboard profile.
    Preset {
        #[command(subcommand)]
        command: PresetCommand,
    },
}

#[derive(Subcommand)]
enum PresetCommand {
    /// Write a portable preset as JSON to stdout.
    Export,
    /// Check a preset against the selected device and profile.
    Import {
        file: PathBuf,
        /// Apply the preset after validation.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum MacroCommand {
    /// Export the macro steps as JSON (slots 1–12).
    Show { slot: u8 },
    /// Replace an unassigned macro slot from a JSON file.
    Write {
        slot: u8,
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Clear an unassigned macro slot.
    Clear {
        slot: u8,
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("open-atk: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<ExitCode, Box<dyn std::error::Error>> {
    match args.command {
        None => tui::run(args.demo, args.device)?,
        Some(Command::Devices { json }) => {
            let mut receivers = if args.demo {
                vec![Snapshot::demo().receiver]
            } else {
                transport::discover()?
            };
            if let Some(path) = args.device {
                receivers.retain(|receiver| receiver.path == path);
                if receivers.is_empty() {
                    return Err(open_atk::Error::UnknownPath(path).into());
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&receivers)?);
            } else if receivers.is_empty() {
                println!("No matching ATK receiver found.");
            } else {
                for receiver in receivers {
                    println!("{}", receiver_label(&receiver));
                }
            }
        }
        Some(Command::Status { json }) => {
            let snapshot = if args.demo {
                Snapshot::demo()
            } else {
                transport::read_snapshot(args.device.as_deref())?
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&snapshot)?);
            } else {
                print_status(&snapshot);
            }
            if snapshot.settings_error.is_some() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Some(Command::Set { options, json }) => {
            if args.demo {
                return Err("`set` requires a real device; use the TUI to try demo editing".into());
            }
            let outcome = transport::apply(args.device.as_deref(), None, options.changes()?)?;
            print_apply(&outcome, json)?;
        }
        Some(Command::Restore { file, json }) => {
            if args.demo {
                return Err("`restore` requires a real device".into());
            }
            let outcome = transport::restore(args.device.as_deref(), &file)?;
            print_apply(&outcome, json)?;
        }
        Some(Command::Macro { command }) => {
            let path = args.device.as_deref();
            if args.demo {
                return Err("macro commands require a real device".into());
            }
            match command {
                MacroCommand::Show { slot } => {
                    let steps = transport::read_macro(path, slot)?;
                    println!("{}", serde_json::to_string_pretty(&steps)?);
                }
                MacroCommand::Write { slot, file, json } => {
                    let steps: Vec<open_atk::macros::MacroStep> = read_json(file)?;
                    print_apply(&transport::write_macro(path, slot, &steps)?, json)?;
                }
                MacroCommand::Clear { slot, json } => {
                    print_apply(&transport::write_macro(path, slot, &[])?, json)?;
                }
            }
        }
        Some(Command::Preset { command }) => {
            if args.demo {
                return Err("preset commands require a real device".into());
            }
            let path = args.device.as_deref();
            match command {
                PresetCommand::Export => {
                    let preset = Preset::from_snapshot(transport::read_snapshot(path)?)?;
                    println!("{}", serde_json::to_string_pretty(&preset)?);
                }
                PresetCommand::Import { file, apply } => {
                    let preset = read_json(file)?;
                    let outcome = transport::import_preset(path, &preset, apply)?;
                    if apply {
                        print_apply(&outcome, false)?;
                    } else if outcome.changed {
                        println!(
                            "Preset is valid and would change settings. Pass --apply to write it."
                        );
                    } else {
                        println!("Preset matches the active onboard profile.");
                    }
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn read_json<T: serde::de::DeserializeOwned>(
    file: PathBuf,
) -> Result<T, Box<dyn std::error::Error>> {
    let mut data = Vec::new();
    File::open(file)?.take(65_537).read_to_end(&mut data)?;
    if data.len() > 65_536 {
        return Err("JSON file is too large".into());
    }
    Ok(serde_json::from_slice(&data)?)
}

fn print_apply(outcome: &ApplyOutcome, json: bool) -> Result<(), serde_json::Error> {
    if json {
        println!("{}", serde_json::to_string_pretty(outcome)?);
    } else {
        println!("{}", apply_label(outcome));
    }
    Ok(())
}

pub(crate) fn receiver_label(receiver: &Receiver) -> String {
    format!(
        "{:04x}:{:04x} · USB revision {:04x} · interface {} · {}",
        receiver.vendor_id,
        receiver.product_id,
        receiver.usb_revision,
        receiver.interface,
        receiver.path,
    )
}

pub(crate) fn battery_label(snapshot: &Snapshot) -> String {
    let battery = &snapshot.battery;
    let charging = if battery.charging { " · charging" } else { "" };
    format!("{}% · {} mV{charging}", battery.percent, battery.millivolts)
}

pub(crate) fn apply_label(outcome: &ApplyOutcome) -> String {
    let rate = outcome.polling_hz.map_or_else(
        || "unknown polling rate".into(),
        |rate| format!("{rate} Hz"),
    );
    let result = if outcome.changed {
        "Verified"
    } else {
        "Already set"
    };
    let backup = outcome.backup.as_ref().map_or_else(String::new, |path| {
        format!(" · Recovery: {}", path.display())
    });
    if let Some(profile) = outcome.profile {
        format!("{result}: onboard profile {profile}{backup}")
    } else {
        let stage = outcome
            .active_stage
            .map_or_else(|| "unknown stage".into(), |stage| format!("stage {stage}"));
        format!("{result}: {stage} · {rate}{backup}")
    }
}

pub(crate) fn identity_label(snapshot: &Snapshot) -> String {
    match &snapshot.identity {
        Some(id) => {
            let [a, b, c] = id.cid_mid;
            let [major, minor] = id.version;
            format!("Mouse ID: {a:02x} {b:02x} {c:02x} · Version: {major:02x}.{minor:02x}")
        }
        None => "Mouse identity and version unavailable".into(),
    }
}

pub(crate) fn performance_lines(settings: &Settings) -> [String; 4] {
    let rate = settings
        .polling_hz
        .map_or_else(|| "unknown".into(), |rate| format!("{rate} Hz"));
    let mode = match settings.sensor_mode {
        SensorMode::Basic => "Basic".into(),
        SensorMode::Competitive => "Competitive".into(),
        SensorMode::CompetitiveMax => "Competitive Max".into(),
        SensorMode::Unknown(code) => format!("unknown ({code:#04x})"),
    };
    [
        format!("Polling rate: {rate}"),
        format!("Sensor mode: {mode}"),
        format!("Debounce: {} ms", settings.debounce_ms),
        format!("Sleep timer: {} s", settings.sleep_seconds),
    ]
}

fn print_status(snapshot: &Snapshot) {
    if snapshot.demo {
        println!("Demo device");
    }
    println!("Receiver: {}", receiver_label(&snapshot.receiver));
    if !snapshot.demo {
        println!("{}", identity_label(snapshot));
        if let Some([major, minor]) = snapshot.receiver_version {
            println!("Receiver firmware: {major:x}.{minor:02x}");
        }
    }
    println!("Battery: {}", battery_label(snapshot));
    if let Some(profile) = snapshot.profile {
        println!("Onboard profile: {profile}");
    }
    if let Some(enabled) = snapshot.long_range {
        println!("Long-range mode: {}", if enabled { "on" } else { "off" });
    }
    if let Some(settings) = &snapshot.settings {
        for line in performance_lines(settings) {
            println!("{line}");
        }
        for line in extra_lines(settings) {
            println!("{line}");
        }
        println!("DPI stages (active: {}):", settings.active_stage);
        for (index, stage) in settings.dpi_stages.iter().enumerate() {
            println!(
                "  {}: {} × {} DPI ({})",
                index + 1,
                stage.x,
                stage.y,
                stage.color
            );
        }
    }
    if let Some(error) = &snapshot.settings_error {
        println!("Settings unavailable: {error}");
    }
}

pub(crate) fn extra_lines(settings: &Settings) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, value) in [
        ("Motion Sync", settings.motion_sync),
        ("Angle snapping", settings.angle_snap),
        ("Ripple control", settings.ripple_control),
        ("Sensor sleep", settings.sensor_sleep_enabled),
        ("DPI indicator", settings.dpi_light),
    ] {
        if let Some(enabled) = value {
            lines.push(format!("{name}: {}", if enabled { "on" } else { "off" }));
        }
    }
    if let Some(code) = settings.lift_off_code {
        lines.push(format!("Lift-off: device code {code}"));
    }
    if let Some(rotation) = settings.rotation {
        lines.push(format!("Sensor rotation: {rotation}°"));
    }
    if let Some(buttons) = settings.buttons {
        let labels = ["left", "right", "middle", "back", "forward", "bottom"];
        for (label, action) in labels.into_iter().zip(buttons) {
            if let ButtonAction::Macro { slot, repeat } = action {
                lines.push(format!("Button {label}: macro {slot} ({repeat:?})"));
                continue;
            }
            if let ButtonAction::Shortcut { key, modifiers } = action {
                lines.push(format!(
                    "Button {label}: {key:?} (modifiers {modifiers:#04x})"
                ));
                continue;
            }
            let action_name = clap::ValueEnum::to_possible_value(&action);
            let name = action_name
                .as_ref()
                .map_or("vendor action", |value| value.get_name());
            lines.push(format!("Button {label}: {name}"));
        }
    }
    lines
}
