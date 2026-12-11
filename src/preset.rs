use serde::{Deserialize, Serialize};

use crate::{
    Changes, DpiEdit, DpiStage, Error, SensorMode, Snapshot,
    protocol::{self, BlockEdit},
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub schema: u8,
    pub model: [u8; 2],
    pub polling_hz: Option<u16>,
    pub active_stage: u8,
    pub dpi_stages: Vec<DpiStage>,
    pub debounce_ms: u8,
    pub sleep_seconds: u16,
    pub sensor_sleep_enabled: Option<bool>,
    pub sensor_mode: SensorMode,
    pub motion_sync: Option<bool>,
    pub angle_snap: Option<bool>,
    pub ripple_control: Option<bool>,
    pub rotation: Option<i8>,
    pub dpi_light: Option<bool>,
}

impl Preset {
    pub fn from_snapshot(snapshot: Snapshot) -> Result<Self, Error> {
        let id = snapshot
            .identity
            .ok_or(Error::Invalid("missing mouse identity"))?;
        let settings = snapshot
            .settings
            .ok_or(Error::Invalid("settings unavailable"))?;
        let [cid, mid, _] = id.cid_mid;
        Ok(Self {
            schema: 1,
            model: [cid, mid],
            polling_hz: settings.polling_hz,
            active_stage: settings.active_stage,
            dpi_stages: settings.dpi_stages,
            debounce_ms: settings.debounce_ms,
            sleep_seconds: settings.sleep_seconds,
            sensor_sleep_enabled: settings.sensor_sleep_enabled,
            sensor_mode: settings.sensor_mode,
            motion_sync: settings.motion_sync,
            angle_snap: settings.angle_snap,
            ripple_control: settings.ripple_control,
            rotation: settings.rotation,
            dpi_light: settings.dpi_light,
        })
    }

    fn changes(&self) -> Result<(Changes, Vec<DpiEdit>), Error> {
        if self.schema != 1 || !(1..=8).contains(&self.dpi_stages.len()) {
            return Err(Error::InvalidEdit(
                "unsupported preset version or DPI stage count",
            ));
        }
        let dpi = self
            .dpi_stages
            .iter()
            .enumerate()
            .map(|(index, stage)| {
                Ok(DpiEdit {
                    stage: index as u8 + 1,
                    values: Some([stage.x, stage.y]),
                    color: Some(parse_color(&stage.color)?),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let changes = Changes {
            polling_hz: self.polling_hz,
            active_stage: Some(self.active_stage),
            stage_count: Some(dpi.len() as u8),
            debounce_ms: Some(self.debounce_ms),
            sleep_seconds: Some(self.sleep_seconds),
            sensor_sleep_enabled: self.sensor_sleep_enabled,
            sensor_mode: Some(self.sensor_mode),
            motion_sync: self.motion_sync,
            angle_snap: self.angle_snap,
            ripple_control: self.ripple_control,
            rotation: self.rotation,
            dpi_light: self.dpi_light,
            ..Changes::default()
        };
        Ok((changes, dpi))
    }

    pub(crate) fn plan(
        &self,
        current: [u8; 10],
        mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
    ) -> Result<([u8; 10], Vec<BlockEdit>), Error> {
        let (changes, dpi) = self.changes()?;
        let general = protocol::plan_general(current, changes)?;
        let mut edits = protocol::plan_settings(current, changes, &mut read)?;
        for stage in dpi {
            let stage_edits = protocol::plan_settings(
                general,
                Changes {
                    dpi: Some(stage),
                    ..Changes::default()
                },
                |address, len| {
                    if let Some(edit) = edits.iter().find(|edit| edit.address == address) {
                        Ok(edit.after.clone())
                    } else {
                        read(address, len)
                    }
                },
            )?;
            for edit in stage_edits {
                if let Some(previous) = edits.iter_mut().find(|prior| prior.address == edit.address)
                {
                    previous.after = edit.after;
                } else {
                    edits.push(edit);
                }
            }
        }
        // Populate the stages before changing the active stage and stage count.
        edits.sort_by_key(|edit| edit.address == 0);
        Ok((general, edits))
    }
}

pub fn parse_color(value: &str) -> Result<[u8; 3], Error> {
    let color = value.strip_prefix('#').unwrap_or(value);
    if color.len() != 6 || !color.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::InvalidEdit("expected six hexadecimal color digits"));
    }
    let rgb = u32::from_str_radix(color, 16)
        .map_err(|_| Error::InvalidEdit("expected six hexadecimal color digits"))?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Ok([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_edits_in_a_shared_dpi_block_before_switching_stage() {
        let mut snapshot = Snapshot::demo();
        snapshot.identity = Some(crate::MouseIdentity {
            cid_mid: [1, 32, 52],
            version: [3, 3],
        });
        let mut preset = Preset::from_snapshot(snapshot).unwrap();
        preset.dpi_stages.truncate(2);
        preset.dpi_stages[0].x = 410;
        preset.dpi_stages[0].y = 420;
        preset.dpi_stages[1].x = 810;
        preset.dpi_stages[1].y = 820;
        let current = [1, 0x54, 2, 0x53, 0, 0x55, 0, 0x55, 0, 0x55];
        let (_, edits) = preset
            .plan(current, |address, _| {
                Ok(match address {
                    0xa9 => vec![1, 0x54, 1, 0x54, 6, 0x4f, 0, 0x55, 0, 0x55],
                    0xb5 => vec![0, 0x55, 6, 0x4f, 0, 0x55],
                    0xbd => vec![0, 0x55, 0, 0x55],
                    0x4c => vec![1, 0x54, 0x80, 0xd5, 3, 0x52, 1, 0x54],
                    0x0c => vec![39, 39, 0, 7, 79, 79, 0, 0xb7],
                    0x2c => vec![255, 0, 0, 0x56, 0, 255, 0, 0x56],
                    _ => panic!("unexpected register {address:#x}"),
                })
            })
            .unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].address, 0x0c);
        assert_eq!(edits[0].after, [40, 41, 0, 4, 80, 81, 0, 0xb4]);
        assert_eq!(edits[1].address, 0);
    }
}
