use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

use hidapi::{BusType, HidApi, HidDevice, MAX_REPORT_DESCRIPTOR_SIZE};
use serde::{Deserialize, Serialize};

use crate::protocol::{self, FRAME_LEN, GENERAL_LEN, Request, WriteKind};
use crate::{
    ApplyOutcome, Changes, Error, MouseIdentity, Receiver, Snapshot,
    macros::{self, MacroStep},
    preset::Preset,
    store,
};

const VENDOR_ID: u16 = 0x373b;
const PRODUCT_ID: u16 = 0x11fe;
const CONFIG_INTERFACE: i32 = 1;
const CONFIG_COLLECTION: &[u8] = &[
    0x06, 0x02, 0xff, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x08, 0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08,
    0x95, 0x10, 0x09, 0x02, 0x81, 0x00, 0x09, 0x02, 0x91, 0x00, 0xc0,
];
const READ_TIMEOUT: Duration = Duration::from_millis(300);
const VERIFY_FOR: Duration = Duration::from_secs(2);
const WRITE_DEVICE_REVISION: u16 = 0x0301;
const WRITE_RECEIVER_VERSION: [u8; 2] = [3, 1];
const WRITE_IDENTITY: MouseIdentity = MouseIdentity {
    cid_mid: [0x01, 0x20, 0x34],
    version: [0x03, 0x03],
};

fn receivers(api: &HidApi) -> Vec<Receiver> {
    let mut receivers: Vec<_> = api
        .device_list()
        .filter(|device| {
            device.vendor_id() == VENDOR_ID
                && device.product_id() == PRODUCT_ID
                && device.interface_number() == CONFIG_INTERFACE
                && matches!(device.bus_type(), BusType::Usb)
        })
        .map(|device| Receiver {
            path: device.path().to_string_lossy().into(),
            vendor_id: device.vendor_id(),
            product_id: device.product_id(),
            usb_revision: device.release_number(),
            interface: device.interface_number(),
            serial: device.serial_number().map(str::to_owned),
        })
        .collect();
    receivers.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    receivers.dedup_by(|a, b| a.path == b.path);
    receivers
}

pub fn discover() -> Result<Vec<Receiver>, Error> {
    let api = HidApi::new().map_err(Error::Enumeration)?;
    Ok(receivers(&api))
}

fn open(path: Option<&str>) -> Result<(Receiver, HidDevice), Error> {
    let api = HidApi::new().map_err(Error::Enumeration)?;
    let receivers = receivers(&api);
    let receiver = match (path, receivers.as_slice()) {
        (Some(path), _) => receivers
            .iter()
            .find(|receiver| receiver.path == path)
            .ok_or_else(|| Error::UnknownPath(path.into()))?,
        (None, []) => return Err(Error::NoReceiver),
        (None, [receiver]) => receiver,
        (None, receivers) => {
            let paths: Vec<_> = receivers
                .iter()
                .map(|receiver| receiver.path.as_str())
                .collect();
            return Err(Error::MultipleReceivers(paths.join(", ")));
        }
    };
    let info = api
        .device_list()
        .find(|device| device.path().to_bytes() == receiver.path.as_bytes())
        .ok_or_else(|| Error::UnknownPath(receiver.path.clone()))?;
    let device = api.open_path(info.path()).map_err(|source| Error::Open {
        path: receiver.path.clone(),
        source,
    })?;
    let opened = device.get_device_info()?;
    if opened.vendor_id() != receiver.vendor_id
        || opened.product_id() != receiver.product_id
        || opened.release_number() != receiver.usb_revision
        || opened.interface_number() != receiver.interface
        || opened.serial_number() != receiver.serial.as_deref()
    {
        return Err(Error::Conflict);
    }

    let mut descriptor = [0; MAX_REPORT_DESCRIPTOR_SIZE];
    let len = device.get_report_descriptor(&mut descriptor)?;
    if !descriptor[..len]
        .windows(CONFIG_COLLECTION.len())
        .any(|collection| collection == CONFIG_COLLECTION)
    {
        return Err(Error::Invalid(
            "configuration HID collection not recognized",
        ));
    }

    Ok((receiver.clone(), device))
}

fn identity(device: &HidDevice) -> Result<MouseIdentity, Error> {
    let cid_mid = exchange(device, Request::MouseId)?
        .try_into()
        .map_err(|_| Error::Invalid("mouse identity length"))?;
    let version = exchange(device, Request::MouseVersion)?
        .try_into()
        .map_err(|_| Error::Invalid("mouse version length"))?;
    Ok(MouseIdentity { cid_mid, version })
}

fn can_write(receiver: &Receiver, identity: &MouseIdentity) -> bool {
    receiver.usb_revision == WRITE_DEVICE_REVISION && identity == &WRITE_IDENTITY
}

pub fn read_snapshot(path: Option<&str>) -> Result<Snapshot, Error> {
    let (receiver, device) = open(path)?;
    let battery = protocol::battery(&exchange(&device, Request::Battery)?)?;
    let identity = identity(&device).ok();
    let receiver_version = receiver_version(&device).ok();
    let profile = read_profile(&device).ok();
    let long_range = exchange(&device, Request::LongRange)
        .ok()
        .and_then(|bytes| match bytes[0] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        });
    let known_mouse = identity
        .as_ref()
        .is_some_and(|id| id.cid_mid[..2] == WRITE_IDENTITY.cid_mid[..2]);
    let can_write = profile.is_some()
        && receiver_version == Some(WRITE_RECEIVER_VERSION)
        && identity.as_ref().is_some_and(|id| can_write(&receiver, id));
    let mut registers = BTreeMap::new();
    let settings = if known_mouse {
        protocol::read_settings(|address, len| {
            let block = read_block(&device, address, len)?;
            registers.insert(address, block.clone());
            Ok(block)
        })
    } else {
        Err(Error::Invalid("mouse model unavailable or not recognized"))
    };
    let (settings, settings_error) = match settings {
        Ok(settings) => (Some(settings), None),
        Err(error) => (None, Some(error.to_string())),
    };
    Ok(Snapshot {
        demo: false,
        receiver,
        battery,
        identity,
        receiver_version,
        profile,
        long_range,
        can_write,
        settings,
        settings_error,
        registers,
    })
}

fn read_profile(device: &HidDevice) -> Result<u8, Error> {
    let raw = exchange(device, Request::Profile)?;
    if raw[0] >= 4 {
        return Err(Error::Invalid("onboard profile index"));
    }
    Ok(raw[0] + 1)
}

fn receiver_version(device: &HidDevice) -> Result<[u8; 2], Error> {
    exchange(device, Request::ReceiverVersion)?
        .try_into()
        .map_err(|_| Error::Invalid("receiver version length"))
}

#[derive(Serialize)]
struct Recovery<'a> {
    schema: u8,
    receiver: &'a Receiver,
    identity: &'a MouseIdentity,
    polling_hz: Option<u16>,
    active_stage: u8,
    profile: u8,
    blocks: &'a [protocol::BlockEdit],
}

#[derive(Deserialize)]
struct RecoveryFile {
    schema: u8,
    receiver: Receiver,
    identity: MouseIdentity,
    profile: u8,
    blocks: Vec<protocol::BlockEdit>,
}

fn open_writer(path: Option<&str>) -> Result<(Receiver, HidDevice, MouseIdentity), Error> {
    let (receiver, device) = open(path)?;
    let identity = identity(&device)?;
    if !can_write(&receiver, &identity) || receiver_version(&device)? != WRITE_RECEIVER_VERSION {
        return Err(Error::UnsupportedWrite);
    }
    Ok((receiver, device, identity))
}

fn check_target(
    baseline: Option<&Snapshot>,
    receiver: &Receiver,
    identity: &MouseIdentity,
    profile: u8,
) -> Result<(), Error> {
    if let Some(baseline) = baseline
        && (baseline.receiver.path != receiver.path
            || baseline.receiver.serial != receiver.serial
            || baseline.identity.as_ref() != Some(identity)
            || baseline.profile != Some(profile))
    {
        return Err(Error::Conflict);
    }
    Ok(())
}

pub fn apply(
    path: Option<&str>,
    baseline: Option<&Snapshot>,
    changes: Changes,
) -> Result<ApplyOutcome, Error> {
    let (directory, _lock) = store::lock_writer()?;
    let (receiver, device, identity) = open_writer(path)?;
    let profile = read_profile(&device)?;
    check_target(baseline, &receiver, &identity, profile)?;
    let current: [u8; 10] = read_block(&device, 0, GENERAL_LEN)?
        .try_into()
        .map_err(|_| Error::Invalid("general settings block length"))?;
    let mut edits = protocol::plan_settings(current, changes, |address, len| {
        read_block(&device, address, len)
    })?;
    if let Some(selected) = changes.profile {
        if !(1..=4).contains(&selected) {
            return Err(Error::InvalidEdit(
                "onboard profile must be between 1 and 4",
            ));
        }
        if changes
            != (Changes {
                profile: Some(selected),
                ..Changes::default()
            })
        {
            return Err(Error::InvalidEdit(
                "switch onboard profiles separately from other settings",
            ));
        }
        if selected != profile {
            edits.push(WriteKind::Profile.plan(vec![profile - 1], selected - 1)?);
        }
    }
    if let Some(long_range) = changes.long_range {
        let before = exchange(&device, Request::LongRange)?;
        let edit = WriteKind::LongRange.plan(before, u8::from(long_range))?;
        if edit.before != edit.after {
            edits.push(edit);
        }
    }
    if let Some(baseline) = baseline
        && edits.iter().any(|edit| !matches_baseline(baseline, edit))
    {
        return Err(Error::Conflict);
    }
    execute_edits(
        &directory,
        &receiver,
        &identity,
        &device,
        &current[..6],
        profile,
        &edits,
    )
}

pub fn restore(path: Option<&str>, file: &Path) -> Result<ApplyOutcome, Error> {
    let mut json = Vec::new();
    File::open(file)?.take(65_537).read_to_end(&mut json)?;
    if json.len() > 65_536 {
        return Err(Error::InvalidEdit("recovery file is too large"));
    }
    let backup: RecoveryFile =
        serde_json::from_slice(&json).map_err(|_| Error::InvalidEdit("invalid recovery file"))?;
    if backup.schema != 2 || !(1..=40).contains(&backup.blocks.len()) {
        return Err(Error::InvalidEdit(
            "unsupported recovery schema or block count",
        ));
    }
    let (directory, _lock) = store::lock_writer()?;
    let (receiver, device, identity) = open_writer(path)?;
    if receiver.vendor_id != backup.receiver.vendor_id
        || receiver.product_id != backup.receiver.product_id
        || receiver.usb_revision != backup.receiver.usb_revision
        || identity != backup.identity
    {
        return Err(Error::Conflict);
    }
    let current = read_block(&device, 0, GENERAL_LEN)?;
    let profile = read_profile(&device)?;
    if backup
        .blocks
        .iter()
        .any(|block| block.kind == WriteKind::Profile)
    {
        if backup.blocks.len() != 1
            || backup.blocks[0].before.first().copied() != backup.profile.checked_sub(1)
        {
            return Err(Error::InvalidEdit(
                "recovery file has conflicting profile data",
            ));
        }
    } else if profile != backup.profile {
        return Err(Error::Conflict);
    }
    let mut addresses = BTreeSet::new();
    let mut edits = Vec::new();
    for saved in backup.blocks.iter().rev() {
        let edit = saved.restoration()?;
        if !addresses.insert((edit.kind, edit.address)) {
            return Err(Error::InvalidEdit("duplicate address in recovery file"));
        }
        let live = exchange(&device, edit.read_request())?;
        if live == edit.after {
            continue;
        }
        if live != edit.before {
            return Err(Error::Conflict);
        }
        edits.push(edit);
    }
    protocol::check_restored_buttons(&edits, |address, len| read_block(&device, address, len))?;
    if edits.iter().any(|edit| edit.kind == WriteKind::Macro) {
        protocol::check_no_assigned_macros(
            |address, len| read_block(&device, address, len),
            |slot| {
                edits.iter().any(|edit| {
                    edit.kind == WriteKind::Macro && macros::slot_at(edit.address) == slot
                })
            },
        )?;
        macros::verify_recovery(&edits, |address, len| read_block(&device, address, len))?;
        edits.sort_by_key(|edit| macros::commit_block(edit.address));
    }
    execute_edits(
        &directory,
        &receiver,
        &identity,
        &device,
        &current[..6],
        profile,
        &edits,
    )
}

pub fn read_macro(path: Option<&str>, slot: u8) -> Result<Vec<MacroStep>, Error> {
    read_macro_with_baseline(path, slot, None)
}

pub fn read_macro_with_baseline(
    path: Option<&str>,
    slot: u8,
    baseline: Option<&Snapshot>,
) -> Result<Vec<MacroStep>, Error> {
    let (receiver, device) = open(path)?;
    let identity = identity(&device)?;
    if identity.cid_mid[..2] != WRITE_IDENTITY.cid_mid[..2] {
        return Err(Error::Invalid("mouse model unavailable or not recognized"));
    }
    if baseline.is_some() {
        check_target(baseline, &receiver, &identity, read_profile(&device)?)?;
    }
    macros::read_slot(slot, |address, len| read_block(&device, address, len))
}

pub fn write_macro(
    path: Option<&str>,
    slot: u8,
    steps: &[MacroStep],
) -> Result<ApplyOutcome, Error> {
    write_macro_with_baseline(path, slot, steps, None)
}

pub fn write_macro_with_baseline(
    path: Option<&str>,
    slot: u8,
    steps: &[MacroStep],
    baseline: Option<(&Snapshot, &[MacroStep])>,
) -> Result<ApplyOutcome, Error> {
    let (directory, _lock) = store::lock_writer()?;
    let (receiver, device, identity) = open_writer(path)?;
    let profile = read_profile(&device)?;
    if let Some((snapshot, original)) = baseline {
        check_target(Some(snapshot), &receiver, &identity, profile)?;
        let current = macros::read_slot(slot, |address, len| read_block(&device, address, len))?;
        if current != original {
            return Err(Error::Conflict);
        }
    }
    let general = read_block(&device, 0, GENERAL_LEN)?;
    protocol::check_no_assigned_macros(
        |address, len| read_block(&device, address, len),
        |bound| bound == slot,
    )?;
    let edits = macros::plan(slot, steps, |address, len| {
        read_block(&device, address, len)
    })?;
    execute_edits(
        &directory,
        &receiver,
        &identity,
        &device,
        &general[..6],
        profile,
        &edits,
    )
}

pub fn import_preset(
    path: Option<&str>,
    preset: &Preset,
    apply: bool,
) -> Result<ApplyOutcome, Error> {
    import_preset_with_baseline(path, preset, apply, None)
}

pub fn import_preset_with_baseline(
    path: Option<&str>,
    preset: &Preset,
    apply: bool,
    baseline: Option<&Snapshot>,
) -> Result<ApplyOutcome, Error> {
    let writer = apply.then(store::lock_writer).transpose()?;
    let (receiver, device, identity) = open_writer(path)?;
    if preset.model != identity.cid_mid[..2] {
        return Err(Error::Conflict);
    }
    let profile = read_profile(&device)?;
    check_target(baseline, &receiver, &identity, profile)?;
    let current: [u8; 10] = read_block(&device, 0, GENERAL_LEN)?
        .try_into()
        .map_err(|_| Error::Invalid("general settings block length"))?;
    let (target_general, edits) =
        preset.plan(current, |address, len| read_block(&device, address, len))?;
    if let Some((directory, _lock)) = writer {
        execute_edits(
            &directory,
            &receiver,
            &identity,
            &device,
            &current[..6],
            profile,
            &edits,
        )
    } else {
        let (polling_hz, _, active_stage) = protocol::general_settings(&target_general[..6])?;
        Ok(ApplyOutcome {
            changed: !edits.is_empty(),
            backup: None,
            polling_hz,
            active_stage: Some(active_stage),
            verified_blocks: Vec::new(),
            profile: None,
        })
    }
}

fn execute_edits(
    directory: &Path,
    receiver: &Receiver,
    identity: &MouseIdentity,
    device: &HidDevice,
    general: &[u8],
    profile: u8,
    edits: &[protocol::BlockEdit],
) -> Result<ApplyOutcome, Error> {
    let previous = protocol::general_settings(general)?;
    let (polling_hz, _, active_stage) = edits
        .iter()
        .find(|edit| edit.kind == WriteKind::Settings && edit.address == 0)
        .map_or(Ok(previous), |edit| {
            protocol::general_settings(&edit.after[..6])
        })?;
    if edits.is_empty() {
        return Ok(ApplyOutcome {
            changed: false,
            backup: None,
            polling_hz,
            active_stage: Some(active_stage),
            verified_blocks: Vec::new(),
            profile: None,
        });
    }

    let backup = store::backup(
        directory,
        &Recovery {
            schema: 2,
            receiver,
            identity,
            polling_hz: previous.0,
            active_stage: previous.2,
            profile,
            blocks: edits,
        },
    )?;
    let mut verified_blocks = Vec::new();
    let mut selected_profile = None;
    for (index, edit) in edits.iter().enumerate() {
        let result = read_profile(device).and_then(|current| {
            if profile != current {
                return Err(Error::Conflict);
            }
            apply_block(device, edit)
        });
        if let Err(error) = result {
            let detail = format!(
                "{:?} at 0x{:04x}: {error} ({index} of {} operations verified)",
                edit.kind,
                edit.address,
                edits.len()
            );
            return Err(Error::UnverifiedWrite { detail, backup });
        }
        if matches!(
            edit.kind,
            WriteKind::Settings | WriteKind::Macro | WriteKind::Shortcut
        ) {
            verified_blocks.push(edit.address);
        } else if edit.kind == WriteKind::Profile {
            selected_profile = Some(edit.after[0] + 1);
        }
    }
    Ok(ApplyOutcome {
        changed: true,
        backup: Some(backup),
        polling_hz: if selected_profile.is_some() {
            None
        } else {
            polling_hz
        },
        active_stage: if selected_profile.is_some() {
            None
        } else {
            Some(active_stage)
        },
        verified_blocks,
        profile: selected_profile,
    })
}

fn matches_baseline(baseline: &Snapshot, edit: &protocol::BlockEdit) -> bool {
    match edit.kind {
        WriteKind::Profile => return baseline.profile == Some(edit.before[0] + 1),
        WriteKind::LongRange => return baseline.long_range == Some(edit.before[0] == 1),
        // The associated active button mapping is checked as a settings block.
        WriteKind::Shortcut => return true,
        WriteKind::Settings | WriteKind::Macro => {}
    }
    baseline
        .registers
        .range(..=edit.address)
        .next_back()
        .is_some_and(|(address, bytes)| {
            let offset = usize::from(edit.address - address);
            bytes.get(offset..offset + edit.before.len()) == Some(edit.before.as_slice())
        })
}

fn read_block(device: &HidDevice, address: u16, len: u8) -> Result<Vec<u8>, Error> {
    exchange(device, Request::Settings { address, len })
}

fn apply_block(device: &HidDevice, edit: &protocol::BlockEdit) -> Result<(), Error> {
    if exchange(device, edit.read_request())? != edit.before {
        return Err(Error::Conflict);
    }
    let sent = send_report(device, &edit.report());
    // The device may return its old values while applying the write.
    // Poll for readback without resending the command.
    let deadline = Instant::now() + VERIFY_FOR;
    loop {
        std::thread::sleep(Duration::from_millis(120));
        let error = match exchange(device, edit.read_request()) {
            Ok(actual) if actual == edit.after => return Ok(()),
            Ok(_) => Error::Invalid("settings readback differs"),
            Err(error) => error,
        };
        if Instant::now() >= deadline {
            return Err(sent.err().unwrap_or(error));
        }
    }
}

fn send_report(device: &HidDevice, report: &[u8; FRAME_LEN]) -> Result<(), Error> {
    if device.write(report)? != FRAME_LEN {
        return Err(Error::Invalid("short output report"));
    }
    Ok(())
}

fn exchange(device: &HidDevice, request: Request) -> Result<Vec<u8>, Error> {
    let mut response = [0; 64];
    send_report(device, &request.report())?;

    let deadline = Instant::now() + READ_TIMEOUT;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let timeout = remaining.as_millis().max(1) as i32;
        let len = device.read_timeout(&mut response, timeout)?;
        if let Some(payload) = request.payload(&response[..len])? {
            return Ok(payload.to_vec());
        }
    }
    Err(Error::Timeout(request.label()))
}
