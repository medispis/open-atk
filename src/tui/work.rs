use std::{
    io::Write,
    path::{Path, PathBuf},
};

use open_atk::{
    ApplyOutcome, Changes, Receiver, Snapshot,
    macros::{self, MacroStep},
    preset::Preset,
    transport,
};

use crate::read_json;

pub(super) enum Task {
    Refresh,
    Discover,
    Settings(Changes),
    ReadMacro(u8),
    WriteMacro(u8, Vec<MacroStep>),
    ReadMacroFile(u8, PathBuf),
    Export(PathBuf, String),
    PreviewPreset(PathBuf),
    ImportPreset(Box<Preset>),
    Restore(PathBuf),
}

impl Task {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Reading device",
            Self::Discover => "Finding receivers",
            Self::Settings(_) => "Applying settings",
            Self::ReadMacro(_) => "Reading macro slot",
            Self::WriteMacro(..) => "Writing macro slot",
            Self::ReadMacroFile(..) => "Validating macro file",
            Self::Export(..) => "Saving JSON",
            Self::PreviewPreset(_) => "Checking preset against the device",
            Self::ImportPreset(_) => "Applying preset",
            Self::Restore(_) => "Restoring from recovery file",
        }
    }

    pub fn writes(&self) -> bool {
        matches!(
            self,
            Self::Settings(_) | Self::WriteMacro(..) | Self::ImportPreset(_) | Self::Restore(_)
        )
    }
}

pub(super) enum Reply {
    Snapshot(Box<Snapshot>),
    Receivers(Vec<Receiver>),
    Applied {
        outcome: ApplyOutcome,
        edited_macro: Option<(u8, Vec<MacroStep>)>,
    },
    Macro(u8, Vec<MacroStep>),
    Review(String, Task),
    Notice(String),
}

pub(super) fn execute(
    task: Task,
    path: Option<&str>,
    snapshot: Option<Snapshot>,
    macro_baseline: Option<(Snapshot, Vec<MacroStep>)>,
) -> Result<Reply, String> {
    let active_path = snapshot
        .as_ref()
        .map(|state| state.receiver.path.as_str())
        .or(path);
    let result: Result<Reply, Box<dyn std::error::Error>> = (|| {
        Ok(match task {
            Task::Refresh => Reply::Snapshot(Box::new(transport::read_snapshot(path)?)),
            Task::Discover => Reply::Receivers(transport::discover()?),
            Task::ReadMacro(slot) => Reply::Macro(
                slot,
                transport::read_macro_with_baseline(active_path, slot, snapshot.as_ref())?,
            ),
            Task::Settings(changes) => Reply::Applied {
                outcome: transport::apply(active_path, snapshot.as_ref(), changes)?,
                edited_macro: None,
            },
            Task::WriteMacro(slot, steps) => Reply::Applied {
                outcome: transport::write_macro_with_baseline(
                    active_path,
                    slot,
                    &steps,
                    Some(
                        macro_baseline
                            .as_ref()
                            .map(|(snapshot, steps)| (snapshot, steps.as_slice()))
                            .ok_or("Open the macro slot before changing it.")?,
                    ),
                )?,
                edited_macro: Some((slot, steps)),
            },
            Task::ReadMacroFile(slot, file) => {
                let steps: Vec<MacroStep> = read_json(file)?;
                macros::validate_steps(&steps)?;
                let summary = format!("Replace macro slot {slot:02} with {} actions.", steps.len());
                Reply::Review(summary, Task::WriteMacro(slot, steps))
            }
            Task::Export(file, data) => {
                let parent = file
                    .parent()
                    .filter(|dir| !dir.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let mut temp = tempfile::NamedTempFile::new_in(parent)?;
                writeln!(temp, "{data}")?;
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&file)?;
                Reply::Notice(format!("Saved {}", file.display()))
            }
            Task::PreviewPreset(file) => {
                let preset: Preset = read_json(file.clone())?;
                if transport::import_preset_with_baseline(
                    active_path,
                    &preset,
                    false,
                    snapshot.as_ref(),
                )?
                .changed
                {
                    Reply::Review(
                        format!(
                            "Apply {} to onboard profile {}?\n{} DPI stages · active stage {} · {}",
                            file.display(),
                            snapshot
                                .as_ref()
                                .and_then(|state| state.profile)
                                .map_or_else(|| "—".into(), |slot| slot.to_string()),
                            preset.dpi_stages.len(),
                            preset.active_stage,
                            preset.polling_hz.map_or_else(
                                || "leave polling unchanged".into(),
                                |rate| format!("{rate} Hz")
                            )
                        ),
                        Task::ImportPreset(Box::new(preset)),
                    )
                } else {
                    Reply::Notice("The preset already matches the active profile.".into())
                }
            }
            Task::ImportPreset(preset) => Reply::Applied {
                outcome: transport::import_preset_with_baseline(
                    active_path,
                    &preset,
                    true,
                    snapshot.as_ref(),
                )?,
                edited_macro: None,
            },
            Task::Restore(file) => Reply::Applied {
                outcome: transport::restore(active_path, &file)?,
                edited_macro: None,
            },
        })
    })();
    result.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exporting_json_does_not_replace_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("my preset.json");
        execute(Task::Export(path.clone(), "[]".into()), None, None, None).unwrap();
        assert!(execute(Task::Export(path.clone(), "{}".into()), None, None, None).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "[]\n");
    }
}
