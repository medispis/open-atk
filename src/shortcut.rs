use crate::{Error, ShortcutKey, protocol::checksum};

const BASE: u16 = 0x100;
const STRIDE: u16 = 32;

pub fn address(index: usize) -> u16 {
    BASE + index as u16 * STRIDE
}

pub fn button_index(address: u16) -> Option<usize> {
    let offset = address.checked_sub(BASE)?;
    let index = offset / STRIDE;
    (index < 6 && matches!(offset % STRIDE, 0 | 10)).then_some(usize::from(index))
}

pub fn encode(key: ShortcutKey, modifiers: u8) -> Result<Vec<u8>, Error> {
    let (page, lo, hi) = match key {
        ShortcutKey::Keyboard(usage) if (4..=0xa4).contains(&usage) => (1, usage, 0),
        ShortcutKey::Media(usage) if (1..=0x29c).contains(&usage) => {
            let [lo, hi] = usage.to_le_bytes();
            (2, lo, hi)
        }
        _ => return Err(Error::InvalidEdit("invalid HID keyboard or consumer usage")),
    };
    let mut bytes = vec![if modifiers == 0 { 2 } else { 4 }];
    if modifiers != 0 {
        bytes.extend([0x80, modifiers, 0]);
    }
    bytes.extend([0x80 | page, lo, hi, 0x40 | page, lo, hi]);
    if modifiers != 0 {
        bytes.extend([0x40, modifiers, 0]);
    }
    bytes.push(checksum(&bytes));
    Ok(bytes)
}

pub fn read(
    index: usize,
    mut read_block: impl FnMut(u16, u8) -> Result<Vec<u8>, Error>,
) -> Result<(ShortcutKey, u8), Error> {
    let start = address(index);
    let mut bytes = read_block(start, 10)?;
    if bytes.len() != 10 {
        return Err(Error::Invalid("keyboard shortcut length"));
    }
    match bytes.first() {
        Some(4) => bytes.extend(read_block(start + 10, 10)?),
        Some(2) => {}
        _ => return Err(Error::InvalidEdit("unsupported stored keyboard shortcut")),
    }
    let (mods, press) = if bytes[0] == 4 { (bytes[2], 4) } else { (0, 1) };
    let key = match bytes.get(press..press + 3) {
        Some(&[0x81, lo, 0]) => ShortcutKey::Keyboard(lo),
        Some(&[0x82, lo, hi]) => ShortcutKey::Media(u16::from_le_bytes([lo, hi])),
        _ => return Err(Error::InvalidEdit("unsupported stored keyboard shortcut")),
    };
    if !bytes.starts_with(&encode(key, mods)?) {
        return Err(Error::InvalidEdit(
            "keyboard shortcut checksum or actions do not match",
        ));
    }
    Ok((key, mods))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_key_and_modifier_down_up_pairs() {
        let key = ShortcutKey::Keyboard(0x73);
        let mut bytes = encode(key, 1).unwrap();
        assert_eq!(
            &bytes[..13],
            &[4, 0x80, 1, 0, 0x81, 0x73, 0, 0x41, 0x73, 0, 0x40, 1, 0]
        );
        bytes.resize(20, 255);
        let read_back = |register, len| {
            let offset = usize::from(register - BASE);
            Ok(bytes[offset..offset + usize::from(len)].to_vec())
        };
        assert_eq!(read(0, read_back).unwrap(), (key, 1));
        bytes[10] ^= 1;
        assert!(
            read(0, |register, len| {
                let offset = usize::from(register - BASE);
                Ok(bytes[offset..offset + usize::from(len)].to_vec())
            })
            .is_err()
        );
    }
}
