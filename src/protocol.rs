use serde::{Deserialize, Serialize};

use crate::{
    Battery, Button, ButtonAction, Changes, DpiStage, Error, MacroRepeat, SensorMode, Settings,
};

pub const FRAME_LEN: usize = 17;
const REPORT_ID: u8 = 0x08;
pub const GENERAL_LEN: u8 = 10;
const RATES: [(u16, u8); 7] = [
    (125, 8),
    (250, 4),
    (500, 2),
    (1000, 1),
    (2000, 16),
    (4000, 32),
    (8000, 64),
];
const POWER: u16 = 0xa9;
const SENSOR: u16 = 0xb5;
const ANGLE: u16 = 0xbd;
const LIGHT: u16 = 0x4c;
const LIFT_OFF: u16 = 0x0a;
const BUTTONS: u16 = 0x60;

#[derive(Clone, Copy)]
pub enum Request {
    Battery,
    MouseId,
    MouseVersion,
    ReceiverVersion,
    Profile,
    LongRange,
    Settings { address: u16, len: u8 },
}

impl Request {
    pub fn label(self) -> &'static str {
        match self {
            Self::Battery => "the battery query",
            Self::MouseId => "the mouse identity query",
            Self::MouseVersion => "the mouse version query",
            Self::ReceiverVersion => "the receiver version query",
            Self::Profile => "the onboard profile query",
            Self::LongRange => "the long-range mode query",
            Self::Settings { .. } => "a settings query",
        }
    }

    fn fields(self) -> (u8, u16, u8) {
        match self {
            Self::Battery => (0x04, 0, 0),
            Self::MouseId => (0x10, 0, 0),
            Self::MouseVersion => (0x12, 0, 0),
            Self::ReceiverVersion => (0x1d, 0, 0),
            Self::Profile => (0x0e, 0, 0),
            Self::LongRange => (0x17, 0, 0),
            Self::Settings { address, len } => (0x08, address, len),
        }
    }

    pub fn report(self) -> [u8; FRAME_LEN] {
        let (command, address, len) = self.fields();
        let mut frame = [0; FRAME_LEN];
        frame[0] = REPORT_ID;
        frame[1] = command;
        frame[3..5].copy_from_slice(&address.to_be_bytes());
        frame[5] = len;
        frame[16] = checksum(&frame[..16]);
        frame
    }

    pub fn payload(self, response: &[u8]) -> Result<Option<&[u8]>, Error> {
        let (command, address, len) = self.fields();
        if response.get(..2) != Some(&[REPORT_ID, command]) {
            return Ok(None);
        }
        if response.len() != FRAME_LEN {
            return Err(Error::Invalid("unexpected report length"));
        }
        if response[3..5] != address.to_be_bytes() {
            return Ok(None);
        }
        if response[2] != 0 || checksum(response) != 0 {
            return Err(Error::Invalid("report status or checksum"));
        }
        // The battery reply advertises two values but also includes a voltage word.
        let expected = match self {
            Self::Battery | Self::MouseVersion | Self::ReceiverVersion => 2,
            Self::MouseId => 3,
            Self::Profile => 1,
            Self::LongRange => 10,
            Self::Settings { .. } => len,
        };
        if response[5] != expected {
            return Err(Error::Invalid("payload length"));
        }
        let bytes = match self {
            Self::Battery => 4,
            _ => usize::from(expected),
        };
        Ok(Some(&response[6..6 + bytes]))
    }
}

fn write_report(command: u8, address: u16, payload: &[u8]) -> [u8; FRAME_LEN] {
    let mut frame = [0; FRAME_LEN];
    frame[0] = REPORT_ID;
    frame[1] = command;
    frame[3..5].copy_from_slice(&address.to_be_bytes());
    frame[5] = payload.len() as u8;
    frame[6..6 + payload.len()].copy_from_slice(payload);
    frame[16] = checksum(&frame[..16]);
    frame
}

pub fn general_settings(bytes: &[u8]) -> Result<(Option<u16>, u8, u8), Error> {
    check_fields(bytes, 2, 6)?;
    let count = bytes[2];
    let active = bytes[4];
    if !(1..=8).contains(&count) || active >= count {
        return Err(Error::Invalid("DPI stage count or active stage"));
    }
    let rate = RATES
        .iter()
        .find(|(_, code)| *code == bytes[0])
        .map(|(rate, _)| *rate);
    Ok((rate, count, active + 1))
}

pub fn plan_general(mut current: [u8; 10], changes: Changes) -> Result<[u8; 10], Error> {
    let (rate_before, count_before, active_before) = general_settings(&current[..6])?;
    let count = changes.stage_count.unwrap_or(count_before);
    if !(1..=8).contains(&count) {
        return Err(Error::InvalidEdit(
            "DPI stage count must be between 1 and 8",
        ));
    }
    if let Some(rate) = changes.polling_hz {
        if rate_before.is_none() {
            return Err(Error::UnverifiedCurrentRate);
        }
        let (_, value) = RATES
            .iter()
            .find(|(hz, _)| *hz == rate)
            .ok_or(Error::PollingRate)?;
        set_pair(&mut current, 0, *value);
    }
    let stage = changes.active_stage.unwrap_or(active_before.min(count));
    if !(1..=count).contains(&stage) {
        return Err(Error::Stage(count));
    }
    set_pair(&mut current, 2, count);
    set_pair(&mut current, 4, stage - 1);
    Ok(current)
}

pub(crate) fn checksum(data: &[u8]) -> u8 {
    data.iter()
        .fold(0x55_u8, |sum, byte| sum.wrapping_sub(*byte))
}

pub fn battery(bytes: &[u8]) -> Result<Battery, Error> {
    let &[percent, charging, high, low] = bytes else {
        return Err(Error::Invalid("battery payload"));
    };
    if percent > 100 || charging > 1 {
        return Err(Error::Invalid("battery percentage or charge state"));
    }
    Ok(Battery {
        percent,
        charging: charging == 1,
        millivolts: u16::from_be_bytes([high, low]),
    })
}

fn check_fields(bytes: &[u8], width: usize, len: usize) -> Result<(), Error> {
    if bytes.len() != len || bytes.chunks_exact(width).any(|field| checksum(field) != 0) {
        return Err(Error::Invalid("settings field length or checksum"));
    }
    Ok(())
}

fn checked_pair(bytes: &[u8], offset: usize) -> Option<u8> {
    let field = bytes.get(offset..offset + 2)?;
    (checksum(field) == 0).then_some(field[0])
}

fn flag(value: u8) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn set_pair(bytes: &mut [u8], offset: usize, value: u8) {
    bytes[offset..offset + 2].copy_from_slice(&[value, checksum(&[value])]);
}

fn decode_axis(low: u8, flags: u8) -> u32 {
    let index = u32::from(low) | (u32::from(flags & 0x0c) << 6);
    let base = if flags & 2 == 0 {
        (index + 1) * 10
    } else {
        10050 + index * 50
    };
    if flags & 1 == 0 { base } else { base * 2 }
}

fn encode_axis(dpi: u32) -> Result<(u8, u8), Error> {
    let (index, flags) = match dpi {
        10..=10000 if dpi.is_multiple_of(10) => (dpi / 10 - 1, 0),
        10050..=30000 if dpi.is_multiple_of(50) => ((dpi - 10050) / 50, 2),
        30100..=42000 if dpi.is_multiple_of(100) => ((dpi / 2 - 10050) / 50, 3),
        _ => {
            return Err(Error::InvalidEdit(
                "DPI must be 10–10000 in steps of 10, 10050–30000 in steps of 50, or 30100–42000 in steps of 100",
            ));
        }
    };
    Ok((index as u8, (((index >> 8) as u8) << 2) | flags))
}

fn with_checksum(values: [u8; 3]) -> [u8; 4] {
    [values[0], values[1], values[2], checksum(&values)]
}

fn encode_dpi([x, y]: [u32; 2]) -> Result<[u8; 4], Error> {
    let (x_low, x_flags) = encode_axis(x)?;
    let (y_low, y_flags) = encode_axis(y)?;
    Ok(with_checksum([x_low, y_low, x_flags | (y_flags << 4)]))
}

fn button_action(bytes: &[u8]) -> ButtonAction {
    match [bytes[0], bytes[1], bytes[2]] {
        [0, 0, 0] => ButtonAction::Disabled,
        [1, 1, 0] => ButtonAction::Left,
        [1, 2, 0] => ButtonAction::Right,
        [1, 4, 0] => ButtonAction::Middle,
        [1, 8, 0] => ButtonAction::Back,
        [1, 16, 0] => ButtonAction::Forward,
        [2, 1, 0] => ButtonAction::DpiCycle,
        [2, 2, 0] => ButtonAction::DpiUp,
        [2, 3, 0] => ButtonAction::DpiDown,
        [6, index @ 0..=11, mode @ (1 | 253 | 254)] => ButtonAction::Macro {
            slot: index + 1,
            repeat: match mode {
                253 => MacroRepeat::Toggle,
                254 => MacroRepeat::Hold,
                _ => MacroRepeat::Once,
            },
        },
        [11, 1, 0] => ButtonAction::ScrollUp,
        [11, 2, 0] => ButtonAction::ScrollDown,
        code => ButtonAction::Other(code),
    }
}

fn encode_button(action: ButtonAction) -> Result<[u8; 4], Error> {
    let values = match action {
        ButtonAction::Disabled => [0, 0, 0],
        ButtonAction::Left => [1, 1, 0],
        ButtonAction::Right => [1, 2, 0],
        ButtonAction::Middle => [1, 4, 0],
        ButtonAction::Back => [1, 8, 0],
        ButtonAction::Forward => [1, 16, 0],
        ButtonAction::DpiCycle => [2, 1, 0],
        ButtonAction::DpiUp => [2, 2, 0],
        ButtonAction::DpiDown => [2, 3, 0],
        ButtonAction::ScrollUp => [11, 1, 0],
        ButtonAction::ScrollDown => [11, 2, 0],
        ButtonAction::Macro { slot, repeat } => {
            if !(1..=12).contains(&slot) {
                return Err(Error::InvalidEdit("macro slot must be in 1–12"));
            }
            let mode = match repeat {
                MacroRepeat::Once => 1,
                MacroRepeat::Hold => 254,
                MacroRepeat::Toggle => 253,
            };
            [6, slot - 1, mode]
        }
        ButtonAction::Shortcut { key, modifiers } => {
            crate::shortcut::encode(key, modifiers)?;
            [5, 0, 0]
        }
        ButtonAction::Other(_) => {
            return Err(Error::InvalidEdit("this button action cannot be written"));
        }
    };
    Ok(with_checksum(values))
}

type ReadBlock<'a> = dyn FnMut(u16, u8) -> Result<Vec<u8>, Error> + 'a;

fn read_buttons(read: &mut ReadBlock<'_>) -> Result<[ButtonAction; 6], Error> {
    let mut list = [ButtonAction::Disabled; 6];
    for (pair, actions) in list.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let block = read(BUTTONS + pair as u16 * 8, 8)?;
        check_fields(&block, 4, 8)?;
        for (index, (action, bytes)) in actions.iter_mut().zip(block.as_chunks::<4>().0).enumerate()
        {
            *action = button_action(bytes);
            if matches!(*action, ButtonAction::Other([5, ..]))
                && let Ok((key, modifiers)) = crate::shortcut::read(pair * 2 + index, &mut *read)
            {
                *action = ButtonAction::Shortcut { key, modifiers };
            }
        }
    }
    Ok(list)
}

pub fn read_settings(
    mut read_block: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<Settings, Error> {
    let general = read_block(0x00, GENERAL_LEN)?;
    let (polling_hz, count, active_stage) = general_settings(general.get(..6).unwrap_or_default())?;

    let mut dpi_stages = Vec::with_capacity(count.into());
    for pair in 0..count.div_ceil(2) {
        let dpi = read_block(0x0c + u16::from(pair) * 8, 8)?;
        let rgb = read_block(0x2c + u16::from(pair) * 8, 8)?;
        if dpi.len() != 8 || rgb.len() != 8 {
            return Err(Error::Invalid("DPI block length"));
        }
        let stages = (count - pair * 2).min(2);
        for stage in 0..usize::from(stages) {
            let offset = stage * 4;
            let values = &dpi[offset..offset + 4];
            let color = &rgb[offset..offset + 4];
            check_fields(values, 4, 4)?;
            check_fields(color, 4, 4)?;
            dpi_stages.push(DpiStage {
                x: decode_axis(values[0], values[2]),
                y: decode_axis(values[1], values[2] >> 4),
                color: format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]),
            });
        }
    }

    let power = read_block(POWER, 10)?;
    let sensor = read_block(SENSOR, 6)?;
    check_fields(&power, 2, 10)?;
    check_fields(&sensor, 2, 6)?;
    let sensor_mode = match sensor[4] {
        0 => SensorMode::Basic,
        1 => SensorMode::Competitive,
        2 => SensorMode::CompetitiveMax,
        unknown => SensorMode::Unknown(unknown),
    };
    Ok(Settings {
        polling_hz,
        active_stage,
        dpi_stages,
        debounce_ms: power[0],
        sleep_seconds: u16::from(power[4]) * 10,
        sensor_sleep_enabled: flag(sensor[0]),
        sensor_mode,
        motion_sync: flag(power[2]),
        angle_snap: flag(power[6]),
        ripple_control: flag(power[8]),
        lift_off_code: read_block(LIFT_OFF, 2)
            .ok()
            .and_then(|block| checked_pair(&block, 0)),
        rotation: read_block(ANGLE, 4).ok().and_then(|block| {
            let enabled = flag(checked_pair(&block, 2)?)?;
            let angle = checked_pair(&block, 0)? as i8;
            if enabled { Some(angle) } else { Some(0) }
        }),
        dpi_light: read_block(LIGHT, 8)
            .ok()
            .and_then(|block| flag(checked_pair(&block, 6)?)),
        buttons: read_buttons(&mut read_block).ok(),
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlockEdit {
    pub address: u16,
    #[serde(default)]
    pub kind: WriteKind,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    #[serde(skip)]
    pub write_len: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteKind {
    #[default]
    Settings,
    Profile,
    LongRange,
    Macro,
    Shortcut,
}

impl WriteKind {
    pub fn request(self, address: u16, len: u8) -> Request {
        match self {
            Self::Settings | Self::Macro | Self::Shortcut => Request::Settings { address, len },
            Self::Profile => Request::Profile,
            Self::LongRange => Request::LongRange,
        }
    }

    fn command(self) -> u8 {
        match self {
            Self::Settings | Self::Macro | Self::Shortcut => 0x07,
            Self::Profile => 0x0f,
            Self::LongRange => 0x16,
        }
    }

    pub fn plan(self, before: Vec<u8>, value: u8) -> Result<BlockEdit, Error> {
        let mut after = before.clone();
        let Some(first) = after.first_mut() else {
            return Err(Error::Invalid("empty setting reply"));
        };
        *first = value;
        let edit = BlockEdit {
            address: 0,
            kind: self,
            write_len: before.len(),
            before,
            after,
        };
        edit.validate_command()?;
        Ok(edit)
    }
}

impl BlockEdit {
    pub fn report(&self) -> [u8; FRAME_LEN] {
        write_report(
            self.kind.command(),
            self.address,
            &self.after[..self.write_len],
        )
    }

    pub fn read_request(&self) -> Request {
        self.kind.request(self.address, self.before.len() as u8)
    }

    fn validate_command(&self) -> Result<(), Error> {
        let (len, max) = match self.kind {
            WriteKind::Profile => (1, 3),
            WriteKind::LongRange => (10, 1),
            WriteKind::Settings | WriteKind::Macro | WriteKind::Shortcut => {
                return Err(Error::InvalidEdit("expected a device command"));
            }
        };
        if self.address != 0
            || self.before.len() != len
            || self.after.len() != len
            || self.before[0] > max
            || self.after[0] > max
            || self.before[1..] != self.after[1..]
        {
            return Err(Error::InvalidEdit(
                "invalid device command or recovery data",
            ));
        }
        Ok(())
    }

    pub fn restoration(&self) -> Result<Self, Error> {
        if self.kind == WriteKind::Shortcut {
            if self.before.len() != 10
                || self.after.len() != 10
                || crate::shortcut::button_index(self.address).is_none()
            {
                return Err(Error::InvalidEdit(
                    "invalid keyboard shortcut recovery block",
                ));
            }
            return Ok(Self {
                kind: self.kind,
                address: self.address,
                before: self.after.clone(),
                after: self.before.clone(),
                write_len: 10,
            });
        }
        if self.kind == WriteKind::Macro {
            if self.before.len() != self.after.len()
                || !crate::macros::macro_address(self.address, self.before.len())
            {
                return Err(Error::InvalidEdit(
                    "invalid macro recovery address or length",
                ));
            }
            return Ok(Self {
                kind: self.kind,
                address: self.address,
                before: self.after.clone(),
                after: self.before.clone(),
                write_len: self.before.len(),
            });
        }
        if self.kind != WriteKind::Settings {
            self.validate_command()?;
            return Ok(Self {
                address: self.address,
                kind: self.kind,
                before: self.after.clone(),
                after: self.before.clone(),
                write_len: self.before.len(),
            });
        }
        let (width, len, offsets): (usize, usize, &[usize]) = match self.address {
            0 => (2, 10, &[0, 2, 4]),
            POWER => (2, 10, &[0, 2, 4, 6, 8]),
            SENSOR => (2, 6, &[0, 2, 4]),
            LIGHT => (2, 8, &[6]),
            ANGLE => (2, 4, &[0, 2]),
            0x0c | 0x14 | 0x1c | 0x24 | 0x2c | 0x34 | 0x3c | 0x44 => (4, 8, &[0, 4]),
            0x60 | 0x64 | 0x68 | 0x6c | 0x70 | 0x74 => (4, 4, &[0]),
            _ => {
                return Err(Error::InvalidEdit(
                    "recovery file includes an unsupported address",
                ));
            }
        };
        if self.before.len() != len || self.after.len() != len {
            return Err(Error::InvalidEdit(
                "recovery file has an invalid block length",
            ));
        }
        for (index, (before, after)) in self
            .before
            .chunks_exact(width)
            .zip(self.after.chunks_exact(width))
            .enumerate()
        {
            let offset = index * width;
            if before != after
                && (!offsets.contains(&offset) || checksum(before) != 0 || checksum(after) != 0)
            {
                return Err(Error::InvalidEdit(
                    "recovery file changes an unsupported or invalid field",
                ));
            }
            if before != after && width == 2 && !valid_pair_value(self.address, offset, before[0]) {
                return Err(Error::InvalidEdit(
                    "recovery file contains an out-of-range value",
                ));
            }
        }
        match self.address {
            0 => {
                if general_settings(&self.before[..6])?.0.is_none() {
                    return Err(Error::UnverifiedCurrentRate);
                }
            }
            0x0c | 0x14 | 0x1c | 0x24 => {
                for (before, after) in self
                    .before
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(self.after.as_chunks::<4>().0)
                {
                    if before != after {
                        encode_dpi([
                            decode_axis(before[0], before[2]),
                            decode_axis(before[1], before[2] >> 4),
                        ])?;
                    }
                }
            }
            0x60 | 0x64 | 0x68 | 0x6c | 0x70 | 0x74
                if button_action(&self.before) != ButtonAction::Other([5, 0, 0]) =>
            {
                encode_button(button_action(&self.before))?;
            }
            _ => {}
        }
        Ok(Self {
            address: self.address,
            kind: self.kind,
            before: self.after.clone(),
            after: self.before.clone(),
            write_len: if self.address == 0 { 6 } else { len },
        })
    }
}

fn valid_pair_value(address: u16, offset: usize, value: u8) -> bool {
    match (address, offset) {
        (POWER, 0) => value <= 20,
        (POWER, 4) | (SENSOR, 2) => value <= 180,
        (SENSOR, 4) => value <= 3,
        (ANGLE, 0) => (-30..=30).contains(&(value as i8)),
        (POWER, 2 | 6 | 8) | (SENSOR, 0) | (ANGLE, 2) | (LIGHT, 6) => value <= 1,
        _ => true,
    }
}

fn edit_block(
    read: &mut ReadBlock<'_>,
    address: u16,
    len: u8,
    patch: impl FnOnce(&mut [u8]) -> Result<(), Error>,
) -> Result<BlockEdit, Error> {
    let before = read(address, len)?;
    if before.len() != usize::from(len) {
        return Err(Error::Invalid("settings block length"));
    }
    let mut after = before.clone();
    patch(&mut after)?;
    Ok(BlockEdit {
        address,
        kind: WriteKind::Settings,
        before,
        after,
        write_len: len.into(),
    })
}

fn edit_pairs(
    read: &mut ReadBlock<'_>,
    edits: &mut Vec<BlockEdit>,
    address: u16,
    len: u8,
    fields: &[(usize, Option<u8>)],
) -> Result<(), Error> {
    if fields.iter().any(|(_, value)| value.is_some()) {
        edits.push(edit_block(read, address, len, |block| {
            for (offset, value) in fields {
                if let Some(value) = value {
                    if !checked_pair(block, *offset)
                        .is_some_and(|prior| valid_pair_value(address, *offset, prior))
                    {
                        return Err(Error::Invalid("cannot restore the current field value"));
                    }
                    set_pair(block, *offset, *value);
                }
            }
            Ok(())
        })?);
    }
    Ok(())
}

pub fn plan_settings(
    current: [u8; 10],
    changes: Changes,
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<Vec<BlockEdit>, Error> {
    let general = plan_general(current, changes)?;
    let count = general[2];
    let mut edits = Vec::new();
    if let Some(dpi) = changes.dpi {
        if !(1..=count).contains(&dpi.stage) {
            return Err(Error::Stage(count));
        }
        let slot = dpi.stage - 1;
        let offset = usize::from(slot % 2) * 4;
        for (base, payload) in [
            (0x0c, dpi.values.map(encode_dpi).transpose()?),
            (0x2c, dpi.color.map(with_checksum)),
        ] {
            if let Some(payload) = payload {
                edits.push(edit_block(
                    &mut read,
                    base + u16::from(slot / 2) * 8,
                    8,
                    |block| {
                        let field = &mut block[offset..offset + 4];
                        check_fields(field, 4, 4)?;
                        if base == 0x0c {
                            encode_dpi([
                                decode_axis(field[0], field[2]),
                                decode_axis(field[1], field[2] >> 4),
                            ])?;
                        }
                        field.copy_from_slice(&payload);
                        Ok(())
                    },
                )?);
            }
        }
    }
    // Validate fields for stages that would become active, including unused pairs.
    for slot in current[2]..count {
        let offset = usize::from(slot % 2) * 4;
        for base in [0x0c, 0x2c] {
            let address = base + u16::from(slot / 2) * 8;
            let value = match edits.iter().find(|edit| edit.address == address) {
                Some(edit) => edit.after.clone(),
                None => read(address, 8)?,
            };
            let field = value
                .get(offset..offset + 4)
                .ok_or(Error::Invalid("DPI stage length"))?;
            check_fields(field, 4, 4)?;
            if base == 0x0c {
                encode_dpi([
                    decode_axis(field[0], field[2]),
                    decode_axis(field[1], field[2] >> 4),
                ])?;
            }
        }
    }

    let sleep = changes
        .sleep_seconds
        .map(|seconds| {
            if !(10..=1800).contains(&seconds) || seconds % 10 != 0 {
                return Err(Error::InvalidEdit(
                    "sleep time must be 10–1800 seconds in steps of 10",
                ));
            }
            Ok((seconds / 10) as u8)
        })
        .transpose()?;
    if changes.debounce_ms.is_some_and(|debounce| debounce > 20) {
        return Err(Error::InvalidEdit("debounce must be 0–20 ms"));
    }
    edit_pairs(
        &mut read,
        &mut edits,
        POWER,
        10,
        &[
            (0, changes.debounce_ms),
            (2, changes.motion_sync.map(u8::from)),
            (4, sleep),
            (6, changes.angle_snap.map(u8::from)),
            (8, changes.ripple_control.map(u8::from)),
        ],
    )?;
    let mode = changes
        .sensor_mode
        .map(|mode| match mode {
            SensorMode::Basic => Ok(0),
            SensorMode::Competitive => Ok(1),
            SensorMode::CompetitiveMax => Ok(2),
            SensorMode::Unknown(_) => Err(Error::InvalidEdit("unsupported sensor mode")),
        })
        .transpose()?;
    edit_pairs(
        &mut read,
        &mut edits,
        SENSOR,
        6,
        &[
            (
                0,
                changes
                    .sensor_sleep_enabled
                    .or(sleep.map(|_| true))
                    .map(u8::from),
            ),
            (2, sleep),
            (4, mode),
        ],
    )?;
    if changes
        .rotation
        .is_some_and(|rotation| !(-30..=30).contains(&rotation))
    {
        return Err(Error::InvalidEdit(
            "sensor rotation must be between −30° and 30°",
        ));
    }
    edit_pairs(
        &mut read,
        &mut edits,
        ANGLE,
        4,
        &[
            (
                0,
                changes
                    .rotation
                    .filter(|angle| *angle != 0)
                    .map(|angle| angle as u8),
            ),
            (2, changes.rotation.map(|angle| u8::from(angle != 0))),
        ],
    )?;
    edit_pairs(
        &mut read,
        &mut edits,
        LIGHT,
        8,
        &[(6, changes.dpi_light.map(u8::from))],
    )?;

    if let Some(edit) = changes.button {
        let index = match edit.button {
            Button::Left => 0,
            Button::Right => 1,
            Button::Middle => 2,
            Button::Back => 3,
            Button::Forward => 4,
            Button::Bottom => 5,
        };
        let mut buttons = read_buttons(&mut read)?;
        let previous = buttons[index];
        if let ButtonAction::Shortcut { key, modifiers } = edit.action {
            if matches!(
                previous,
                ButtonAction::Shortcut { .. } | ButtonAction::Other([5, ..])
            ) {
                return Err(Error::InvalidEdit(
                    "assign a basic action before replacing a stored shortcut",
                ));
            }
            let content = crate::shortcut::encode(key, modifiers)?;
            for (chunk, values) in content.chunks(10).enumerate() {
                let mut block = edit_block(
                    &mut read,
                    crate::shortcut::address(index) + chunk as u16 * 10,
                    10,
                    |data| {
                        data[..values.len()].copy_from_slice(values);
                        Ok(())
                    },
                )?;
                block.kind = WriteKind::Shortcut;
                edits.push(block);
            }
        }
        if let ButtonAction::Macro { slot, .. } = edit.action
            && crate::macros::read_slot(slot, &mut read)?.is_empty()
        {
            return Err(Error::InvalidEdit(
                "write a macro to the slot before assigning it",
            ));
        }
        buttons[index] = edit.action;
        if !buttons.contains(&ButtonAction::Left) {
            return Err(Error::InvalidEdit(
                "at least one button must retain primary click",
            ));
        }
        edits.push(edit_block(
            &mut read,
            BUTTONS + index as u16 * 4,
            4,
            |block| {
                check_fields(block, 4, 4)?;
                encode_button(previous)?;
                block.copy_from_slice(&encode_button(edit.action)?);
                Ok(())
            },
        )?);
    }

    edits.push(BlockEdit {
        address: 0,
        kind: WriteKind::Settings,
        before: current.to_vec(),
        after: general.to_vec(),
        write_len: 6,
    });
    edits.retain(|edit| edit.before != edit.after);
    Ok(edits)
}

pub fn check_restored_buttons(
    edits: &[BlockEdit],
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<(), Error> {
    let relevant = |edit: &BlockEdit| {
        (BUTTONS..=BUTTONS + 20).contains(&edit.address) || edit.kind == WriteKind::Shortcut
    };
    if !edits.iter().any(relevant) {
        return Ok(());
    }
    let mut buttons = read_buttons(&mut read)?;
    let mut shortcut_blocks = std::collections::BTreeMap::new();
    for edit in edits.iter().filter(|edit| relevant(edit)) {
        if edit.kind == WriteKind::Shortcut {
            let index = crate::shortcut::button_index(edit.address)
                .ok_or(Error::Invalid("shortcut address"))?;
            if matches!(
                buttons[index],
                ButtonAction::Shortcut { .. } | ButtonAction::Other([5, ..])
            ) {
                return Err(Error::InvalidEdit(
                    "disarm the keyboard shortcut before restoring its storage",
                ));
            }
            shortcut_blocks.insert(edit.address, edit.after.clone());
            continue;
        }
        let index = usize::from((edit.address - BUTTONS) / 4);
        let mut action = button_action(&edit.after);
        if action == ButtonAction::Other([5, 0, 0]) {
            let (key, modifiers) = crate::shortcut::read(index, |address, len| {
                if let Some(after) = shortcut_blocks.get(&address) {
                    Ok(after.clone())
                } else {
                    read(address, len)
                }
            })?;
            action = ButtonAction::Shortcut { key, modifiers };
        }
        if let ButtonAction::Macro { slot, .. } = action
            && crate::macros::read_slot(slot, &mut read)?.is_empty()
        {
            return Err(Error::InvalidEdit(
                "cannot restore a binding to an empty macro slot",
            ));
        }
        buttons[index] = action;
        if !buttons.contains(&ButtonAction::Left) {
            return Err(Error::InvalidEdit(
                "at least one button must retain primary click",
            ));
        }
    }
    Ok(())
}

pub fn check_no_assigned_macros(
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
    slots: impl Fn(u8) -> bool,
) -> Result<(), Error> {
    if read_buttons(&mut read)?
        .into_iter()
        .any(|button| match button {
            ButtonAction::Macro { slot, .. } => slots(slot),
            ButtonAction::Other([6, index, _]) => slots(index.saturating_add(1)),
            _ => false,
        })
    {
        return Err(Error::InvalidEdit(
            "remove onboard macro assignments before editing macro slots",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_exchange_matches_target_capture() {
        assert_eq!(Request::Battery.report()[16], 0x49);
        let reply = [8, 4, 0, 0, 0, 2, 25, 0, 15, 0, 0, 0, 0, 0, 0, 0, 31];
        let battery = battery(Request::Battery.payload(&reply).unwrap().unwrap()).unwrap();
        assert_eq!(battery.percent, 25);
        assert!(!battery.charging);
        assert_eq!(battery.millivolts, 3840);
    }

    #[test]
    fn general_write_changes_only_verified_fields() {
        let existing = [1, 0x54, 4, 0x51, 1, 0x54, 9, 0x4c, 7, 0x4e];
        let changes = Changes {
            polling_hz: Some(500),
            active_stage: Some(1),
            ..Changes::default()
        };
        let expected = [2, 0x53, 4, 0x51, 0, 0x55, 9, 0x4c, 7, 0x4e];
        assert_eq!(plan_general(existing, changes).unwrap(), expected);
        assert_eq!(
            write_report(0x07, 0, &expected[..6]),
            [
                8, 7, 0, 0, 0, 6, 2, 0x53, 4, 0x51, 0, 0x55, 0, 0, 0, 0, 0x41
            ]
        );
        assert_eq!(plan_general(expected, changes).unwrap(), expected);
    }

    #[test]
    fn recovery_cannot_modify_reserved_fields() {
        let mut before = vec![1, 0x54, 4, 0x51, 1, 0x54, 0, 0x55, 0, 0x55];
        let after = before.clone();
        set_pair(&mut before, 6, 1);
        let edit = BlockEdit {
            address: 0,
            kind: WriteKind::Settings,
            before,
            after,
            write_len: 6,
        };
        assert!(edit.restoration().is_err());
    }

    #[test]
    fn macro_assignment_uses_zero_based_slots_and_firmware_repeat_modes() {
        for (repeat, value) in [
            (MacroRepeat::Once, 1),
            (MacroRepeat::Hold, 254),
            (MacroRepeat::Toggle, 253),
        ] {
            let action = ButtonAction::Macro { slot: 1, repeat };
            let payload = encode_button(action).unwrap();
            assert_eq!(payload[..3], [6, 0, value]);
            assert_eq!(button_action(&payload), action);
        }
    }

    #[test]
    fn rejects_invalid_stage_and_a_rate_without_a_verified_restore() {
        let existing = [0, 0x55, 4, 0x51, 1, 0x54, 0, 0x55, 0, 0x55];
        assert!(matches!(
            plan_general(
                existing,
                Changes {
                    active_stage: Some(5),
                    ..Changes::default()
                }
            ),
            Err(Error::Stage(4))
        ));
        assert!(matches!(
            plan_general(
                existing,
                Changes {
                    polling_hz: Some(500),
                    ..Changes::default()
                }
            ),
            Err(Error::UnverifiedCurrentRate)
        ));
    }

    #[test]
    fn ignores_unrelated_reports_and_rejects_malformed_replies() {
        let request = Request::Settings {
            address: 0x0c,
            len: 8,
        };
        let mut reply = [
            8, 8, 0, 0, 0x0c, 8, 0x27, 0x27, 0, 7, 0x4f, 0x4f, 0, 0xb7, 0, 0, 0x87,
        ];
        assert!(request.payload(&[2, 8]).unwrap().is_none());
        assert!(request.payload(&reply).unwrap().is_some());
        reply[4] = 0x14;
        assert!(request.payload(&reply).unwrap().is_none());
        reply[4] = 0x0c;
        reply[7] = 1;
        assert!(request.payload(&reply).is_err());
        assert!(request.payload(&reply[..8]).is_err());
    }

    #[test]
    fn decodes_a_single_active_stage_without_reading_inactive_stages() {
        let settings = read_settings(|address, len| {
            let block: &[u8] = match address {
                0x00 => &[1, 0x54, 1, 0x54, 0, 0x55, 0, 0x55, 0, 0x55],
                0x0c => &[0x27, 0x27, 0, 7, 0, 0, 0, 0],
                0x2c => &[0xff, 0, 0, 0x56, 0, 0, 0, 0],
                0xa9 => &[1, 0x54, 1, 0x54, 6, 0x4f, 0, 0x55, 0, 0x55],
                0xb5 => &[0, 0x55, 6, 0x4f, 0, 0x55],
                0x14 | 0x34 => panic!("unexpected inactive DPI block: {address:#x}"),
                _ => return Err(Error::Invalid("unavailable optional register")),
            };
            assert_eq!(block.len(), usize::from(len));
            Ok(block.to_vec())
        })
        .unwrap();
        assert_eq!(settings.active_stage, 1);
        assert_eq!(settings.polling_hz, Some(1000));
        assert_eq!(settings.dpi_stages.len(), 1);
        assert_eq!(settings.dpi_stages[0].x, 400);
        assert_eq!(settings.dpi_stages[0].y, 400);
        assert_eq!(settings.dpi_stages[0].color, "#FF0000");
    }

    #[test]
    fn encodes_paw3950_ultra_dpi_at_each_resolution_boundary() {
        assert_eq!(encode_dpi([400, 800]).unwrap(), [39, 79, 0, 0xdf]);
        for dpi in [10, 800, 10000, 10050, 30000, 30100, 42000] {
            let [x, y, flags, checksum] = encode_dpi([dpi, 42000]).unwrap();
            assert_eq!(decode_axis(x, flags), dpi);
            assert_eq!(decode_axis(y, flags >> 4), 42000);
            assert_eq!(super::checksum(&[x, y, flags, checksum]), 0);
        }
        for dpi in [0, 801, 10010, 30050, 42001] {
            assert!(encode_dpi([dpi, 800]).is_err());
        }
    }

    #[test]
    fn writes_dpi_without_touching_other_stage_and_updates_both_sleep_fields() {
        let general = [1, 0x54, 4, 0x51, 1, 0x54, 0, 0x55, 0, 0x55];
        let changes = Changes {
            dpi: Some(crate::DpiEdit {
                stage: 1,
                values: Some([800, 900]),
                color: None,
            }),
            sleep_seconds: Some(120),
            ..Changes::default()
        };
        let edits = plan_settings(general, changes, |address, _| {
            Ok(match address {
                0x0c => [0x27, 0x27, 0, 7, 0x4f, 0x4f, 0, 0xb7].to_vec(),
                POWER => [1, 0x54, 1, 0x54, 6, 0x4f, 0, 0x55, 0, 0x55].to_vec(),
                SENSOR => [0, 0x55, 6, 0x4f, 0, 0x55].to_vec(),
                _ => panic!("unexpected block: {address:#x}"),
            })
        })
        .unwrap();
        assert_eq!(edits[0].before[4..], edits[0].after[4..]);
        assert_eq!(edits[1].after[4], 12);
        assert_eq!(edits[2].after, [1, 0x54, 12, 0x49, 0, 0x55]);
    }
}
