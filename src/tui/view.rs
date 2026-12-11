use std::path::PathBuf;

use clap::ValueEnum;
use open_atk::{
    ButtonAction, Receiver, Settings, Snapshot, WRITABLE_RATES, macros,
    preset::{Preset, parse_color},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Cell, Clear, Paragraph, Row as TableRow, Table, TableState, Tabs, Wrap,
    },
};

use super::{Dialog, Screen, Tone, settings_from, work::Task};
use crate::{identity_label, receiver_label};

const ACCENT: Color = Color::Cyan;
const MUTED: Color = Color::DarkGray;
const GREEN: Color = Color::LightGreen;
const YELLOW: Color = Color::Yellow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Overview,
    Dpi,
    Sensor,
    Buttons,
    Macros,
    Profiles,
}

impl Tab {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Dpi,
        Self::Sensor,
        Self::Buttons,
        Self::Macros,
        Self::Profiles,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Dpi => "DPI",
            Self::Sensor => "Sensor",
            Self::Buttons => "Buttons",
            Self::Macros => "Macros",
            Self::Profiles => "Profiles",
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    pub fn next(self, step: usize) -> Self {
        Self::ALL[(self.index() + step) % Self::ALL.len()]
    }

    pub fn rows(self, screen: &Screen) -> Vec<Row> {
        let Some(snapshot) = &screen.snapshot else {
            return Vec::new();
        };
        let editable = screen.can_write() && screen.read_error.is_none();
        let mut rows = match self {
            Self::Overview => Vec::new(),
            Self::Dpi => snapshot.settings.as_ref().map(dpi_rows).unwrap_or_default(),
            Self::Sensor => snapshot
                .settings
                .as_ref()
                .map(sensor_rows)
                .unwrap_or_default(),
            Self::Buttons => snapshot
                .settings
                .as_ref()
                .map(button_rows)
                .unwrap_or_default(),
            Self::Macros => return macro_rows(screen, editable),
            Self::Profiles => return profile_rows(screen, snapshot, editable),
        };
        if !editable {
            for row in &mut rows {
                row.action = None;
            }
        }
        rows
    }
}

pub(super) struct Row {
    label: String,
    value: String,
    help: &'static str,
    pub action: Option<Action>,
    swatch: Option<Color>,
}

impl Row {
    fn new(label: impl Into<String>, value: impl Into<String>, help: &'static str) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            help,
            action: None,
            swatch: None,
        }
    }

    fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }

    fn input(self, args: impl Into<String>, initial: impl Into<String>) -> Self {
        let editor = Editor {
            title: self.label.clone(),
            hint: self.help,
            kind: InputKind::Setting(args.into()),
        };
        self.action(Action::Input(editor, initial.into()))
    }

    fn choices(self, args: &str, values: impl IntoIterator<Item = impl ToString>) -> Self {
        let items = values
            .into_iter()
            .map(|value| {
                let value = value.to_string();
                let args = format!("{args} {value}");
                let summary = format!("{} → {value}", self.label);
                Row::new(value, "", "").action(Action::Setting { args, summary })
            })
            .collect();
        let title = self.label.clone();
        self.action(Action::Menu(title, items))
    }

    fn toggle(self, args: &str, current: Option<bool>) -> Self {
        if current.is_some() {
            self.choices(args, ["on", "off"])
        } else {
            self
        }
    }
}

pub(super) enum Action {
    Setting { args: String, summary: String },
    Menu(String, Vec<Row>),
    Input(Editor, String),
    Run(Task),
    Confirm(String, Task),
    MacroList,
    MacroDraft(Vec<macros::MacroStep>),
    DiscardMacro,
    RemoveMacro(usize),
    SaveMacro(u8),
    Device(String),
}

pub(super) fn receiver_menu(receivers: Vec<Receiver>) -> Action {
    let rows = receivers
        .into_iter()
        .map(|receiver| {
            Row::new(
                receiver.path.clone(),
                format!("{:04x}:{:04x}", receiver.vendor_id, receiver.product_id),
                "Use this USB receiver.",
            )
            .action(Action::Device(receiver.path))
        })
        .collect();
    Action::Menu("Select receiver".into(), rows)
}

pub(super) struct Editor {
    title: String,
    hint: &'static str,
    kind: InputKind,
}

enum InputKind {
    Setting(String),
    MacroJson(u8),
    MacroStep(Option<usize>),
    MacroImport(u8),
    MacroExport,
    PresetImport,
    PresetExport,
    Restore,
}

impl Editor {
    pub fn command() -> Self {
        Self {
            title: "Command".into(),
            hint: "Enter set arguments, for example --dpi-stage 2 --dpi 800x850.",
            kind: InputKind::Setting(String::new()),
        }
    }

    pub fn submit(&self, text: &str, screen: &Screen) -> Result<Action, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Enter a value or file path.".into());
        }
        Ok(match &self.kind {
            InputKind::Setting(prefix) => {
                let args = format!("{prefix} {text}");
                let changes = settings_from(&args)?;
                let summary = if prefix.is_empty() {
                    text.to_owned()
                } else {
                    format!("{} → {text}", self.title)
                };
                Action::Confirm(summary, Task::Settings(changes))
            }
            InputKind::MacroJson(slot) => {
                let steps = serde_json::from_str::<Vec<macros::MacroStep>>(text)
                    .map_err(|error| error.to_string())?;
                macros::validate_steps(&steps).map_err(|error| error.to_string())?;
                Action::Confirm(
                    format!("Replace macro {slot:02} with {} actions?", steps.len()),
                    Task::WriteMacro(*slot, steps),
                )
            }
            InputKind::MacroStep(index) => {
                let mut fields = text.split_whitespace();
                let name = fields
                    .next()
                    .ok_or("Enter an action, HID usage, and delay.")?;
                let action = serde_json::from_value(serde_json::Value::String(name.into()))
                    .map_err(|_| "Use key_down, key_up, modifier_down, modifier_up, mouse_down, or mouse_up.")?;
                let usage = fields.next().ok_or("Enter a HID usage.")?;
                let usage = match usage.strip_prefix("0x") {
                    Some(hex) => u8::from_str_radix(hex, 16),
                    None => usage.parse(),
                }
                .map_err(|_| "The HID usage must fit in one byte.")?;
                let delay_ms = fields
                    .next()
                    .ok_or("Enter a delay in milliseconds.")?
                    .parse()
                    .map_err(|_| "Enter a delay between 0 and 65535 ms.")?;
                if fields.next().is_some() {
                    return Err("Enter exactly three fields: action, usage, and delay.".into());
                }
                let (_, saved) = screen
                    .macro_view
                    .as_ref()
                    .ok_or("Open a macro slot first.")?;
                let mut steps = screen.macro_draft.as_ref().unwrap_or(saved).clone();
                let step = macros::MacroStep {
                    action,
                    usage,
                    delay_ms,
                };
                if let Some(index) = index {
                    *steps
                        .get_mut(*index)
                        .ok_or("Macro action is no longer available.")? = step;
                } else if steps.len() < 70 {
                    steps.push(step);
                } else {
                    return Err("The macro already has 70 actions.".into());
                }
                Action::MacroDraft(steps)
            }
            InputKind::MacroImport(slot) => {
                Action::Run(Task::ReadMacroFile(*slot, PathBuf::from(text)))
            }
            InputKind::MacroExport => {
                let (_, steps) = screen
                    .macro_view
                    .as_ref()
                    .ok_or("Open a macro slot first.")?;
                Action::Run(Task::Export(
                    PathBuf::from(text),
                    serde_json::to_string_pretty(steps).map_err(|error| error.to_string())?,
                ))
            }
            InputKind::PresetImport => Action::Run(Task::PreviewPreset(PathBuf::from(text))),
            InputKind::PresetExport => {
                let snapshot = screen
                    .snapshot
                    .clone()
                    .ok_or("No device snapshot is available.")?;
                let preset = Preset::from_snapshot(snapshot).map_err(|error| error.to_string())?;
                Action::Run(Task::Export(
                    PathBuf::from(text),
                    serde_json::to_string_pretty(&preset).map_err(|error| error.to_string())?,
                ))
            }
            InputKind::Restore => Action::Confirm(
                format!("Restore the recorded settings from {text}?"),
                Task::Restore(PathBuf::from(text)),
            ),
        })
    }
}

fn file_row(title: &'static str, hint: &'static str, kind: InputKind) -> Row {
    Row::new(title, "JSON file", hint).action(Action::Input(
        Editor {
            title: title.into(),
            hint,
            kind,
        },
        String::new(),
    ))
}

fn text(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "Unavailable".into(), |value| value.to_string())
}

fn flag(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "On",
        Some(false) => "Off",
        None => "Unavailable",
    }
}

fn dpi_rows(settings: &Settings) -> Vec<Row> {
    let count = settings.dpi_stages.len();
    let mut rows = vec![
        Row::new("Active stage", format!("{:02} / {count:02}", settings.active_stage), "Choose the DPI stage the mouse uses now.")
            .choices("--stage", 1..=count),
        Row::new("Stage count", count.to_string(), "Enable up to eight onboard DPI stages. Newly enabled stages must already contain valid values.")
            .choices("--stage-count", 1..=8),
    ];
    for (index, stage) in settings.dpi_stages.iter().enumerate() {
        let slot = index + 1;
        let tag = if slot == usize::from(settings.active_stage) {
            " ›"
        } else {
            ""
        };
        rows.push(
            Row::new(format!("Stage {slot:02} · X/Y{tag}"), format!("{} × {} DPI", stage.x, stage.y),
                "Enter one DPI value or XxY for separate axes. Valid steps are 10, 50, or 100 depending on the range.")
                .input(format!("--dpi-stage {slot} --dpi"), format!("{}x{}", stage.x, stage.y)),
        );
        let mut color = Row::new(
            format!("Stage {slot:02} · color"),
            &stage.color,
            "Enter six hexadecimal digits for this stage's indicator color.",
        )
        .input(
            format!("--dpi-stage {slot} --color"),
            stage.color.trim_start_matches('#'),
        );
        color.swatch = parse_color(&stage.color)
            .ok()
            .map(|[r, g, b]| Color::Rgb(r, g, b));
        rows.push(color);
    }
    rows.push(
        Row::new(
            "DPI indicator",
            flag(settings.dpi_light),
            "Enable or disable the mouse's DPI indicator.",
        )
        .toggle("--dpi-light", settings.dpi_light),
    );
    rows
}

fn sensor_rows(settings: &Settings) -> Vec<Row> {
    let toggle = |label, value, help, arg| Row::new(label, flag(value), help).toggle(arg, value);
    let mode = enum_name(&settings.sensor_mode).unwrap_or_else(|| "Unknown".into());
    let polling = settings.polling_hz.map(|rate| format!("{rate} Hz"));
    let mut rows = vec![
        Row::new("Polling rate", text(polling), "Set the report rate over the 8K Nano receiver.")
            .choices("--polling", WRITABLE_RATES),
        Row::new("Sensor mode", mode, "Choose Basic, Competitive, or Competitive Max.")
            .choices("--sensor-mode", ["basic", "competitive", "competitive-max"]),
        Row::new("Debounce", format!("{} ms", settings.debounce_ms), "Enter the switch debounce delay in milliseconds (0–20).")
            .input("--debounce", settings.debounce_ms.to_string()),
        Row::new("Sleep timeout", format!("{} s", settings.sleep_seconds), "Enter 10–1800 seconds in steps of ten. Changing the timeout enables sensor sleep unless explicitly overridden.")
            .input("--sleep", settings.sleep_seconds.to_string()),
        toggle("Sensor sleep", settings.sensor_sleep_enabled, "Enable or disable sensor sleep.", "--sensor-sleep"),
        toggle("Motion Sync", settings.motion_sync, "Synchronize sensor samples with USB reports.", "--motion-sync"),
        toggle("Angle snapping", settings.angle_snap, "Smooth pointer movement along straight axes.", "--angle-snap"),
        toggle("Ripple control", settings.ripple_control, "Toggle sensor ripple filtering.", "--ripple-control"),
        Row::new("Lift-off", settings.lift_off_code.map_or_else(|| "Unavailable".into(), |code| format!("Code {code} · read only")),
            "The exact distance mapping for this sensor is unverified."),
    ];
    if let Some(angle) = settings.rotation {
        rows.push(
            Row::new(
                "Sensor rotation",
                format!("{angle}°"),
                "Enter −30 to 30 degrees. Zero disables rotation.",
            )
            .input("--rotation", angle.to_string()),
        );
    }
    rows
}

fn enum_name(value: &impl ValueEnum) -> Option<String> {
    value
        .to_possible_value()
        .map(|name| name.get_name().to_owned())
}

fn button_rows(settings: &Settings) -> Vec<Row> {
    let Some(buttons) = settings.buttons else {
        return Vec::new();
    };
    ["left", "right", "middle", "back", "forward", "bottom"]
        .into_iter()
        .zip(buttons)
        .map(|(button, action)| {
            let value = match action {
                ButtonAction::Macro { slot, repeat } => format!("Macro {slot:02} · {}", enum_name(&repeat).unwrap_or_default()),
                ButtonAction::Shortcut { key, modifiers } => format!("{key:?} · mods {modifiers:#04x}"),
                ButtonAction::Other(_) => "Vendor assignment".into(),
                action => enum_name(&action).unwrap_or_else(|| "Unknown".into()),
            };
            let menu = button_menu(button);
            Row::new(button, value, "Choose a mouse, DPI, scroll, shortcut, media, or macro action. At least one button must retain primary click.")
                .action(Action::Menu(format!("Assign {button} button"), menu))
        })
        .collect()
}

fn button_menu(button: &str) -> Vec<Row> {
    let macros = (1..=12)
        .map(|slot| {
            Row::new(
                format!("Slot {slot:02}"),
                "Repeat mode",
                "The macro must contain actions before it can be bound.",
            )
            .choices(
                &format!("--button {button} --macro-slot {slot} --macro-repeat"),
                ["once", "hold", "toggle"],
            )
        })
        .collect();
    let mut rows = vec![
        Row::new(
            "Keyboard shortcut",
            "Key + modifiers",
            "Enter a HID usage and optional modifier mask, for example --key 0x73 --modifiers 1.",
        )
        .input(format!("--button {button}"), "--key "),
        Row::new(
            "Media key",
            "Consumer HID",
            "Enter a consumer HID usage, for example 0xcd for Play/Pause.",
        )
        .input(format!("--button {button} --media"), "0xcd"),
        Row::new(
            "Onboard macro",
            "Slot + repeat mode",
            "Choose a populated macro slot and repeat mode.",
        )
        .action(Action::Menu("Macro slot".into(), macros)),
    ];
    rows.extend(
        ButtonAction::value_variants()
            .iter()
            .filter_map(enum_name)
            .map(|name| {
                let args = format!("--button {button} --action {name}");
                let summary = format!("{} button → {name}", button);
                Row::new(name, "Built-in", "").action(Action::Setting { args, summary })
            }),
    );
    rows
}

fn macro_rows(screen: &Screen, editable: bool) -> Vec<Row> {
    let Some((slot, saved)) = &screen.macro_view else {
        return (1..=12)
            .map(|slot| {
                Row::new(
                    format!("Slot {slot:02}"),
                    "Open",
                    "Read the onboard macro. Slots belong to the current mouse configuration.",
                )
                .action(Action::Run(Task::ReadMacro(slot)))
            })
            .collect();
    };
    let steps = screen.macro_draft.as_ref().unwrap_or(saved);
    let mut rows = vec![
        Row::new("All slots", "← Back", "Return to the list of macro slots.")
            .action(Action::MacroList),
        file_row(
            "Export macro",
            "Enter a new JSON path. Existing files are not overwritten.",
            InputKind::MacroExport,
        ),
    ];
    if editable {
        rows.push(
            Row::new(
                "Add action",
                "Draft",
                "Append a keyboard, modifier, or mouse action.",
            )
            .action(macro_step_editor(None, "key_down 4 10".into())),
        );
    }
    if screen.macro_draft.is_some() {
        if editable {
            rows.push(
                Row::new(
                    "Save draft",
                    format!("{} actions", steps.len()),
                    "Validate and apply the action sequence.",
                )
                .action(Action::SaveMacro(*slot)),
            );
        }
        rows.push(
            Row::new(
                "Discard draft",
                "Revert editor",
                "Return to the last verified macro. No device write.",
            )
            .action(Action::DiscardMacro),
        );
    } else if editable {
        rows.extend([
            Row::new("Edit macro", format!("{} actions", steps.len()), "Edit the JSON array of actions. Each press needs a matching release.")
                .action(Action::Input(
                    Editor { title: format!("Edit macro {slot:02}"), hint: "Ctrl+U clears the entry. Replace the JSON array or load a file from the macro tab.", kind: InputKind::MacroJson(*slot) },
                    serde_json::to_string(steps).unwrap_or_default(),
                )),
            file_row("Import macro", "Enter a macro JSON path. The file is validated before review.", InputKind::MacroImport(*slot)),
            Row::new("Clear macro", "Empty slot", "Remove all steps. Unassign bound slots before changing them.")
                .action(Action::Confirm(format!("Clear macro slot {slot:02}?"), Task::WriteMacro(*slot, Vec::new()))),
        ]);
    }
    rows.extend(steps.iter().enumerate().map(|(index, step)| {
        let row = Row::new(
            format!("{:02} · {:?}", index + 1, step.action),
            format!("0x{:02x} · {} ms", step.usage, step.delay_ms),
            "Edit or remove this step. Changes stay in the draft until you save.",
        );
        if !editable {
            return row;
        }
        let token = match step.action {
            macros::Action::KeyDown => "key_down",
            macros::Action::KeyUp => "key_up",
            macros::Action::ModifierDown => "modifier_down",
            macros::Action::ModifierUp => "modifier_up",
            macros::Action::MouseDown => "mouse_down",
            macros::Action::MouseUp => "mouse_up",
        };
        row.action(Action::Menu(
            format!("Macro action {:02}", index + 1),
            vec![
                Row::new("Edit action", "", "").action(macro_step_editor(
                    Some(index),
                    format!("{token} 0x{:02x} {}", step.usage, step.delay_ms),
                )),
                Row::new("Remove action", "", "").action(Action::RemoveMacro(index)),
            ],
        ))
    }));
    rows
}

fn macro_step_editor(index: Option<usize>, text: String) -> Action {
    Action::Input(
        Editor {
            title: "Macro action".into(),
            hint: "Action, HID usage, and delay in ms. Example: key_down 4 10, matched by key_up 4 10.",
            kind: InputKind::MacroStep(index),
        },
        text,
    )
}

fn profile_rows(screen: &Screen, snapshot: &Snapshot, editable: bool) -> Vec<Row> {
    let mut rows = vec![
        Row::new(
            "Onboard profile",
            text(snapshot.profile),
            "Switch profiles before editing settings for a different slot.",
        )
        .choices("--profile", 1..=4),
    ];
    rows.push(
        Row::new(
            "Long-range wireless",
            flag(snapshot.long_range),
            "Use the receiver's long-range mode.",
        )
        .toggle("--long-range", snapshot.long_range),
    );
    if !editable {
        for row in &mut rows {
            row.action = None;
        }
    }
    if !screen.demo && screen.read_error.is_none() && snapshot.settings.is_some() {
        rows.push(file_row(
            "Export preset",
            "Save DPI, polling, sensor, and power settings to a new JSON file.",
            InputKind::PresetExport,
        ));
    }
    if editable && !screen.demo {
        rows.push(file_row(
            "Import preset",
            "Check a preset against the active profile before applying it.",
            InputKind::PresetImport,
        ));
        rows.push(file_row("Restore recovery file", "Restore from a recovery file if the current values still match the recorded operation.", InputKind::Restore));
        if let Some(path) = &screen.last_backup {
            rows.push(
                Row::new(
                    "Restore last change",
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy(),
                    "Use the recovery file from this session.",
                )
                .action(Action::Confirm(
                    format!("Restore from {}?", path.display()),
                    Task::Restore(path.clone()),
                )),
            );
        }
    }
    rows
}

fn panel(title: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
}

fn kv(label: impl Into<String>, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![
        Span::styled(label.into(), Style::new().fg(ACCENT)),
        Span::raw(value.into()),
    ])
}

fn paragraph<'a>(lines: Vec<Line<'a>>, title: &str) -> Paragraph<'a> {
    Paragraph::new(lines)
        .block(panel(title))
        .wrap(Wrap { trim: true })
}

pub(super) fn draw(frame: &mut Frame, screen: &Screen) {
    let area = frame.area();
    if area.width < 26 || area.height < 7 {
        frame.render_widget(Paragraph::new("open-atk · enlarge terminal"), area);
        return;
    }
    let [header, tabs, content, status, footer] = Layout::vertical([
        Constraint::Length(if area.height >= 15 { 3 } else { 1 }),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    let (state, color) = if screen.demo {
        ("DEMO", YELLOW)
    } else if screen.job.is_some() {
        ("BUSY", YELLOW)
    } else if screen.read_error.is_some() {
        ("OFFLINE / STALE", Color::LightRed)
    } else if screen.can_write() {
        ("CONNECTED", GREEN)
    } else {
        ("READ ONLY", YELLOW)
    };
    let mut brand = vec![Span::styled(
        " open-atk ",
        Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
    )];
    if header.width >= 58 {
        brand.push(Span::raw(" /  X1 Ultra Max 2.0    "));
    }
    brand.push(Span::styled(format!("[ {state} ]"), Style::new().fg(color)));
    let header_text = Paragraph::new(Line::from(brand));
    if header.height == 3 {
        frame.render_widget(header_text.block(panel("DEVICE CONSOLE")), header);
    } else {
        frame.render_widget(header_text, header);
    }

    let labels = Tab::ALL.iter().enumerate().map(|(index, tab)| {
        if tabs.width >= 71 {
            format!("{} {}", index + 1, tab.title())
        } else if tabs.width >= 47 {
            ["Home", "DPI", "Sensor", "Keys", "Macro", "Profiles"][index].into()
        } else if tab == &screen.tab && tabs.width >= 31 {
            format!("{} {}", index + 1, tab.title())
        } else {
            (index + 1).to_string()
        }
    });
    frame.render_widget(
        Tabs::new(labels)
            .select(screen.tab.index())
            .divider("│")
            .style(Style::new().fg(ACCENT))
            .highlight_style(
                Style::new()
                    .fg(YELLOW)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
            ),
        tabs,
    );
    if screen.tab == Tab::Overview {
        overview(frame, content, screen);
    } else {
        workspace(frame, content, screen);
    }
    let status_line = if let Some(job) = &screen.job {
        Span::styled(format!(" ◌ {}…", job.label), Style::new().fg(YELLOW))
    } else if let Some((tone, message)) = &screen.notice {
        let color = match tone {
            Tone::Info => ACCENT,
            Tone::Success => GREEN,
            Tone::Error => Color::LightRed,
        };
        Span::styled(format!(" • {message}"), Style::new().fg(color))
    } else {
        Span::styled(" ◆ Ready", Style::new().fg(ACCENT))
    };
    frame.render_widget(Paragraph::new(Line::from(status_line)), status);
    frame.render_widget(
        Paragraph::new(keys(&[
            ("1–6 / Tab", "tabs"),
            ("↑↓", "select"),
            ("Enter", "open"),
            ("?", "help"),
            ("r", "read"),
            ("q", "quit"),
        ])),
        footer,
    );
    if let Some(dialog) = &screen.dialog {
        draw_dialog(frame, area, dialog);
    }
}

fn overview(frame: &mut Frame, area: Rect, screen: &Screen) {
    let Some(snapshot) = &screen.snapshot else {
        let message = screen
            .read_error
            .as_deref()
            .unwrap_or("Searching for the ATK 8K Nano receiver…");
        frame.render_widget(
            paragraph(
                vec![Line::from(message), Line::from("Press r to refresh.")],
                "CONNECTION",
            ),
            area,
        );
        return;
    };
    let battery = &snapshot.battery;
    let filled = usize::from(battery.percent) * 16 / 100;
    let charge_color = if battery.percent <= 20 { YELLOW } else { GREEN };
    let mut live = vec![
        Line::from(vec![
            Span::styled(
                format!("{}%", battery.percent),
                Style::new().fg(charge_color).add_modifier(Modifier::BOLD),
            ),
            Span::raw(if battery.charging {
                " · Charging"
            } else {
                " · Battery"
            }),
        ]),
        Line::from(vec![
            Span::styled("━".repeat(filled), Style::new().fg(charge_color)),
            Span::styled("─".repeat(16 - filled), Style::new().fg(MUTED)),
            Span::raw(format!("  {} mV", battery.millivolts)),
        ]),
    ];
    if let Some(settings) = &snapshot.settings {
        if let Some(dpi) = settings
            .dpi_stages
            .get(usize::from(settings.active_stage.saturating_sub(1)))
        {
            live.push(kv(
                "Active DPI   ",
                format!(
                    "{} × {}  ·  stage {:02}",
                    dpi.x, dpi.y, settings.active_stage
                ),
            ));
        }
        live.push(kv(
            "Polling      ",
            text(settings.polling_hz.map(|rate| format!("{rate} Hz"))),
        ));
    }
    live.push(kv(
        "Onboard      ",
        text(
            snapshot
                .profile
                .map(|profile| format!("Profile {profile} / 4")),
        ),
    ));
    let mut device = vec![
        Line::from("ATK X1 Ultra Max 2.0"),
        kv("Transport    ", "8K Nano · 2.4 GHz"),
        Line::from(receiver_label(&snapshot.receiver)),
    ];
    if !screen.demo {
        device.push(Line::from(identity_label(snapshot)));
    }
    if let Some([major, minor]) = snapshot.receiver_version {
        device.push(kv("Receiver FW  ", format!("{major:x}.{minor:02x}")));
    }
    if let Some(reason) = snapshot
        .settings_error
        .as_ref()
        .or(screen.read_error.as_ref())
    {
        device.push(Line::styled(reason, Style::new().fg(YELLOW)));
    }
    if area.width >= 76 {
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(44), Constraint::Percentage(56)])
                .areas(area);
        frame.render_widget(paragraph(live, "TELEMETRY"), left);
        frame.render_widget(paragraph(device, "HARDWARE"), right);
    } else if area.height >= 13 {
        let [top, bottom] =
            Layout::vertical([Constraint::Length(8), Constraint::Min(5)]).areas(area);
        frame.render_widget(paragraph(live, "TELEMETRY"), top);
        frame.render_widget(paragraph(device, "HARDWARE"), bottom);
    } else {
        frame.render_widget(paragraph(live, "TELEMETRY"), area);
    }
}

fn workspace(frame: &mut Frame, area: Rect, screen: &Screen) {
    let rows = screen.tab.rows(screen);
    if rows.is_empty() {
        let reason = screen
            .snapshot
            .as_ref()
            .and_then(|state| state.settings_error.as_deref())
            .or(screen.read_error.as_deref())
            .unwrap_or("No values are available in this view.");
        frame.render_widget(
            paragraph(vec![Line::from(reason)], screen.tab.title()),
            area,
        );
        return;
    }
    let title = if screen.tab == Tab::Macros {
        screen
            .macro_view
            .as_ref()
            .map(|(slot, _)| format!("MACRO {slot:02}"))
            .unwrap_or_else(|| "MACRO SLOTS".into())
    } else {
        screen.tab.title().to_uppercase()
    };
    let selected = screen.selected.min(rows.len() - 1);
    if area.width >= 88 {
        let [table_area, details] =
            Layout::horizontal([Constraint::Percentage(67), Constraint::Percentage(33)])
                .areas(area);
        render_table(frame, table_area, &title, &rows, selected);
        let row = &rows[selected];
        frame.render_widget(
            paragraph(
                vec![
                    Line::styled(
                        &row.label,
                        Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Line::from(row.value.as_str()),
                    Line::default(),
                    Line::from(row.help),
                    Line::default(),
                    if row.action.is_some() {
                        keys(&[("Enter", "open")])
                    } else {
                        Line::from("Read only")
                    },
                ],
                "DETAILS",
            ),
            details,
        );
    } else {
        render_table(frame, area, &title, &rows, selected);
    }
}

fn render_table(frame: &mut Frame, area: Rect, title: &str, rows: &[Row], selected: usize) {
    let items = rows.iter().map(|row| {
        let value = if let Some(color) = row.swatch {
            Line::from(vec![
                Span::styled("■ ", Style::new().fg(color)),
                Span::raw(&row.value),
            ])
        } else {
            Line::raw(&row.value)
        };
        TableRow::new([Cell::from(row.label.as_str()), Cell::from(value)])
    });
    let mut table = Table::new(
        items,
        [Constraint::Percentage(52), Constraint::Percentage(48)],
    )
    .block(panel(title))
    .highlight_symbol("› ")
    .row_highlight_style(Style::new().fg(YELLOW).add_modifier(Modifier::BOLD));
    if area.height >= 7 {
        table = table.header(TableRow::new(["SETTING", "CURRENT"]).style(Style::new().fg(ACCENT)));
    }
    frame.render_stateful_widget(
        table,
        area,
        &mut TableState::new().with_selected(Some(selected)),
    );
}

fn keys(pairs: &[(&str, &str)]) -> Line<'static> {
    Line::from(
        pairs
            .iter()
            .flat_map(|(key, label)| {
                [
                    Span::styled(
                        format!(" {key} "),
                        Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("{label}  ")),
                ]
            })
            .collect::<Vec<_>>(),
    )
}

fn draw_dialog(frame: &mut Frame, area: Rect, dialog: &Dialog) {
    let height = match dialog {
        Dialog::Menu { rows, .. } => (rows.len() + 4).min(16) as u16,
        Dialog::Input { error, .. } => {
            if error.is_some() {
                14
            } else {
                9
            }
        }
        Dialog::Review { .. } => 9,
        Dialog::Help | Dialog::Message { .. } => 12,
    };
    let width = area.width.saturating_sub(2).min(70);
    let height = height.min(area.height.saturating_sub(2));
    let dialog_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, dialog_area);
    match dialog {
        Dialog::Menu {
            title,
            rows,
            selected,
        } => render_table(frame, dialog_area, title, rows, *selected),
        Dialog::Input {
            editor,
            text,
            cursor,
            error,
        } => {
            let limit = usize::from(width.saturating_sub(6));
            let before: String = text[..*cursor]
                .chars()
                .rev()
                .take(limit)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let after: String = text[*cursor..].chars().take(limit).collect();
            let mut lines = vec![
                Line::from(editor.hint),
                Line::default(),
                Line::from(vec![
                    Span::styled(" › ", Style::new().fg(ACCENT)),
                    Span::raw(before),
                    Span::styled("▏", Style::new().fg(YELLOW)),
                    Span::raw(after),
                ]),
                keys(&[
                    ("Enter", "continue"),
                    ("Ctrl+U", "clear"),
                    ("Esc", "cancel"),
                ]),
            ];
            if let Some(error) = error {
                lines.extend(
                    error
                        .lines()
                        .map(|line| Line::styled(line, Style::new().fg(Color::LightRed))),
                );
            }
            frame.render_widget(paragraph(lines, &editor.title), dialog_area);
        }
        Dialog::Review { summary, .. } => {
            let block =
                panel("REVIEW CHANGE").title_bottom(keys(&[("a", "apply"), ("Esc", "cancel")]));
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(summary.as_str()),
                    Line::default(),
                    Line::from("Writes are verified and save a recovery file."),
                ])
                .block(block)
                .wrap(Wrap { trim: true }),
                dialog_area,
            );
        }
        Dialog::Help => frame.render_widget(
            paragraph(
                vec![
                    keys(&[("1–6 / Tab / ←→", "switch tabs")]),
                    keys(&[("↑↓ / j k", "select"), ("PgUp/PgDn", "move")]),
                    keys(&[("Enter", "open or edit"), ("Esc", "back or cancel")]),
                    keys(&[
                        (":", "set command"),
                        ("d", "receivers"),
                        ("r", "refresh"),
                        ("q", "quit"),
                    ]),
                    Line::default(),
                    Line::from("Macros: read, edit, import, export, or clear a slot."),
                    Line::from("Profiles: switch slots, manage presets, or restore changes."),
                    keys(&[("m", "show full status message")]),
                ],
                "KEYBOARD GUIDE",
            ),
            dialog_area,
        ),
        Dialog::Message {
            title,
            text,
            offset,
        } => {
            let block = panel(title).title_bottom(keys(&[("↑↓", "scroll"), ("Esc", "close")]));
            let inner = block.inner(dialog_area);
            let message = Paragraph::new(text.as_str()).wrap(Wrap { trim: true });
            let last = message
                .line_count(inner.width)
                .saturating_sub(usize::from(inner.height));
            frame.render_widget(
                message
                    .scroll(((*offset).min(u16::try_from(last).unwrap_or(u16::MAX)), 0))
                    .block(block),
                dialog_area,
            );
        }
    }
}
