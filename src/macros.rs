use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    Error,
    protocol::{BlockEdit, WriteKind, checksum},
};

const BASE: u16 = 768;
const SLOT_SIZE: u16 = 384;
const SLOT_COUNT: u8 = 12;
const COUNT_OFFSET: u16 = 31;
const MAX_STEPS: u8 = 70;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MacroStep {
    pub action: Action,
    pub usage: u8,
    pub delay_ms: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    KeyDown,
    KeyUp,
    ModifierDown,
    ModifierUp,
    MouseDown,
    MouseUp,
}

impl Action {
    fn code(self) -> (u8, bool) {
        match self {
            Self::KeyDown => (1, true),
            Self::KeyUp => (1, false),
            Self::ModifierDown => (0, true),
            Self::ModifierUp => (0, false),
            Self::MouseDown => (4, true),
            Self::MouseUp => (4, false),
        }
    }

    fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            0x81 => Ok(Self::KeyDown),
            0x41 => Ok(Self::KeyUp),
            0x80 => Ok(Self::ModifierDown),
            0x40 => Ok(Self::ModifierUp),
            0x84 => Ok(Self::MouseDown),
            0x44 => Ok(Self::MouseUp),
            _ => Err(Error::InvalidEdit(
                "macro contains an action open-atk cannot edit",
            )),
        }
    }
}

fn slot_base(slot: u8) -> Result<u16, Error> {
    if !(1..=SLOT_COUNT).contains(&slot) {
        return Err(Error::InvalidEdit("macro slot must be in 1–12"));
    }
    Ok(BASE + u16::from(slot - 1) * SLOT_SIZE)
}

pub fn validate_steps(steps: &[MacroStep]) -> Result<(), Error> {
    if steps.len() > usize::from(MAX_STEPS) {
        return Err(Error::InvalidEdit("a macro can have at most 70 actions"));
    }
    let mut held = BTreeSet::new();
    for step in steps {
        let (kind, down) = step.action.code();
        let usage = step.usage;
        let valid = match kind {
            0 => usage.is_power_of_two(),
            1 => (4..=0xa4).contains(&usage),
            4 => usage.is_power_of_two() && usage <= 16,
            _ => false,
        };
        if !valid {
            return Err(Error::InvalidEdit(
                "invalid HID key, modifier mask, or mouse button",
            ));
        }
        let key = (kind, usage);
        if (down && !held.insert(key)) || (!down && !held.remove(&key)) {
            return Err(Error::InvalidEdit(
                "macro has a duplicate press or unmatched release",
            ));
        }
    }
    if !held.is_empty() {
        return Err(Error::InvalidEdit(
            "macro must release every key and button it presses",
        ));
    }
    Ok(())
}

pub(crate) fn read_slot(
    slot: u8,
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<Vec<MacroStep>, Error> {
    let start = slot_base(slot)? + COUNT_OFFSET;
    let count = read(start, 1)?;
    let &[count] = count.as_slice() else {
        return Err(Error::Invalid("macro count"));
    };
    if matches!(count, 0 | 255) {
        return Ok(Vec::new());
    }
    if count > MAX_STEPS {
        return Err(Error::Invalid("macro step count"));
    }
    let mut payload = vec![count];
    let len = u16::from(count) * 5 + 1;
    for offset in (0..len).step_by(10) {
        let size = (len - offset).min(10) as u8;
        payload.extend(read(start + 1 + offset, size)?);
    }
    if payload.len() != usize::from(len) + 1 || checksum(&payload) != 0 {
        return Err(Error::Invalid("macro length or checksum"));
    }
    let steps = payload[1..payload.len() - 1]
        .as_chunks::<5>()
        .0
        .iter()
        .map(|&[flags, usage, reserved, delay_hi, delay_lo]| {
            if reserved != 0 {
                return Err(Error::InvalidEdit("unsupported macro action"));
            }
            Ok(MacroStep {
                action: Action::from_code(flags)?,
                usage,
                delay_ms: u16::from_be_bytes([delay_hi, delay_lo]),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    validate_steps(&steps)?;
    Ok(steps)
}

pub(crate) fn plan(
    slot: u8,
    steps: &[MacroStep],
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<Vec<BlockEdit>, Error> {
    validate_steps(steps)?;
    let base = slot_base(slot)?;
    if read_slot(slot, &mut read)? == steps {
        return Ok(Vec::new());
    }
    let mut data = vec![255; usize::from(COUNT_OFFSET)];
    data[0] = 8;
    data[1..9].fill(2);
    data.push(steps.len() as u8);
    for step in steps {
        let (kind, down) = step.action.code();
        let [high, low] = step.delay_ms.to_be_bytes();
        data.extend([
            kind | if down { 0x80 } else { 0x40 },
            step.usage,
            0,
            high,
            low,
        ]);
    }
    data.push(checksum(&data[usize::from(COUNT_OFFSET)..]));
    let mut edits = Vec::new();
    for (index, after) in data.chunks(10).enumerate() {
        let address = base + (index * 10) as u16;
        let before = read(address, after.len() as u8)?;
        if before.len() != after.len() {
            return Err(Error::Invalid("macro block size"));
        }
        if before != after {
            edits.push(BlockEdit {
                address,
                before,
                after: after.to_vec(),
                kind: WriteKind::Macro,
                write_len: after.len(),
            });
        }
    }
    edits.sort_by_key(|edit| commit_block(edit.address));
    Ok(edits)
}

pub(crate) fn macro_address(address: u16, len: usize) -> bool {
    (BASE..BASE + u16::from(SLOT_COUNT) * SLOT_SIZE).contains(&address)
        && ((address - BASE) % SLOT_SIZE).is_multiple_of(10)
        && (1..=10).contains(&len)
        && usize::from((address - BASE) % SLOT_SIZE) + len <= usize::from(SLOT_SIZE)
}

pub(crate) fn commit_block(address: u16) -> bool {
    macro_address(address, 1) && (address - BASE) % SLOT_SIZE == 30
}

pub(crate) fn slot_at(address: u16) -> u8 {
    ((address - BASE) / SLOT_SIZE) as u8 + 1
}

pub(crate) fn verify_recovery(
    edits: &[BlockEdit],
    mut read: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<(), Error> {
    let slots: BTreeSet<_> = edits
        .iter()
        .filter(|edit| edit.kind == WriteKind::Macro)
        .map(|edit| slot_at(edit.address))
        .collect();
    for slot in slots {
        read_slot(slot, |address, len| {
            let mut raw = read(address, len)?;
            let range = address..address + u16::from(len);
            for edit in edits.iter().filter(|edit| edit.kind == WriteKind::Macro) {
                for (offset, value) in edit.after.iter().enumerate() {
                    let byte = edit.address + offset as u16;
                    if range.contains(&byte) {
                        raw[usize::from(byte - address)] = *value;
                    }
                }
            }
            Ok(raw)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_plan_commits_count_last_and_recovery_restores_blank_slot() {
        let steps = [
            MacroStep {
                action: Action::KeyDown,
                usage: 4,
                delay_ms: 10,
            },
            MacroStep {
                action: Action::KeyUp,
                usage: 4,
                delay_ms: 20,
            },
        ];
        let mut memory = [255; SLOT_SIZE as usize];
        let edits = plan(1, &steps, |address, len| {
            let start = usize::from(address - BASE);
            Ok(memory[start..start + usize::from(len)].to_vec())
        })
        .unwrap();
        assert!(commit_block(edits.last().unwrap().address));
        for edit in &edits {
            let start = usize::from(edit.address - BASE);
            memory[start..start + edit.after.len()].copy_from_slice(&edit.after);
        }
        let read = |address, len| {
            let start = usize::from(address - BASE);
            Ok(memory[start..start + usize::from(len)].to_vec())
        };
        assert_eq!(read_slot(1, read).unwrap(), steps);
        let restore = edits
            .iter()
            .map(BlockEdit::restoration)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        verify_recovery(&restore, read).unwrap();
    }

    #[test]
    fn refuses_a_macro_that_leaves_a_key_pressed() {
        assert!(
            validate_steps(&[MacroStep {
                action: Action::KeyDown,
                usage: 4,
                delay_ms: 10
            }])
            .is_err()
        );
    }
}
