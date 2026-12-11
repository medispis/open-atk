mod view;
mod work;

use std::{
    io::{self, IsTerminal},
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

use clap::Parser;
use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
};
use open_atk::{
    Button, Changes, DpiStage, Snapshot,
    macros::{self, MacroStep},
};

use crate::{apply_label, set::SetOptions};
use view::{Action, Editor, Row, Tab};
use work::{Reply, Task};

pub fn run(demo: bool, path: Option<String>) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "the TUI needs a terminal; use `open-atk status`",
        ));
    }

    let mut terminal = ratatui::try_init()?;
    let result = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|_| event_loop(&mut terminal, Screen::new(demo, path)));
    let paste = execute!(io::stdout(), DisableBracketedPaste);
    let restore = ratatui::try_restore();
    result.and(paste).and(restore)
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, mut screen: Screen) -> io::Result<()> {
    let mut redraw = true;
    loop {
        if screen.receive() || redraw {
            terminal.draw(|frame| view::draw(frame, &screen))?;
            redraw = false;
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if screen.key(key) {
                    return Ok(());
                }
                redraw = true;
            }
            Event::Resize(..) => redraw = true,
            Event::Paste(paste) => {
                if let Some(Dialog::Input {
                    text,
                    cursor,
                    error,
                    ..
                }) = &mut screen.dialog
                {
                    let mut available = 12_000_usize.saturating_sub(text.len());
                    let paste: String = paste
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .take_while(|c| {
                            let Some(left) = available.checked_sub(c.len_utf8()) else {
                                return false;
                            };
                            available = left;
                            true
                        })
                        .collect();
                    text.insert_str(*cursor, &paste);
                    *cursor += paste.len();
                    *error = None;
                    redraw = true;
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Info,
    Success,
    Error,
}

enum Dialog {
    Menu {
        title: String,
        rows: Vec<Row>,
        selected: usize,
    },
    Input {
        editor: Editor,
        text: String,
        cursor: usize,
        error: Option<String>,
    },
    Review {
        summary: String,
        task: Task,
    },
    Message {
        title: &'static str,
        text: String,
        offset: u16,
    },
    Help,
}

struct Job {
    label: &'static str,
    writes: bool,
    refreshing: bool,
    receiver: Receiver<Result<Reply, String>>,
}

struct Screen {
    demo: bool,
    path: Option<String>,
    tab: Tab,
    selected: usize,
    snapshot: Option<Snapshot>,
    read_error: Option<String>,
    job: Option<Job>,
    dialog: Option<Dialog>,
    notice: Option<(Tone, String)>,
    last_backup: Option<PathBuf>,
    macro_view: Option<(u8, Vec<MacroStep>)>,
    macro_baseline: Option<Snapshot>,
    macro_draft: Option<Vec<MacroStep>>,
    demo_macros: [Vec<MacroStep>; 12],
}

impl Screen {
    fn new(demo: bool, path: Option<String>) -> Self {
        let mut screen = Self {
            demo,
            path,
            tab: Tab::Overview,
            selected: 0,
            snapshot: demo.then(Snapshot::demo),
            read_error: None,
            job: None,
            dialog: None,
            notice: None,
            last_backup: None,
            macro_view: None,
            macro_baseline: None,
            macro_draft: None,
            demo_macros: std::array::from_fn(|_| Vec::new()),
        };
        screen.refresh();
        screen
    }

    fn message(&mut self, tone: Tone, text: impl Into<String>) {
        self.notice = Some((tone, text.into()));
    }

    fn refresh(&mut self) {
        if !self.demo && self.job.is_none() {
            self.spawn(Task::Refresh);
        }
    }

    fn spawn(&mut self, task: Task) {
        if self.job.is_some() {
            return;
        }
        if task.writes() && !self.demo && (self.read_error.is_some() || !self.can_write()) {
            self.message(
                Tone::Error,
                "Refresh a supported device before applying changes.",
            );
            return;
        }
        if self.demo && self.simulate(&task) {
            return;
        }
        let label = task.label();
        let writes = task.writes();
        let refreshing = matches!(task, Task::Refresh);
        let path = self.path.clone();
        let snapshot = self.snapshot.clone();
        let macro_baseline = self
            .macro_baseline
            .clone()
            .zip(self.macro_view.as_ref().map(|(_, steps)| steps.clone()));
        let (send, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = send.send(work::execute(
                task,
                path.as_deref(),
                snapshot,
                macro_baseline,
            ));
        });
        self.job = Some(Job {
            label,
            writes,
            refreshing,
            receiver,
        });
    }

    fn receive(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                Err("Background operation ended unexpectedly.".into())
            }
        };
        let refreshing = job.refreshing;
        let wrote = job.writes;
        self.job = None;
        match result {
            Ok(Reply::Snapshot(snapshot)) => {
                self.snapshot = Some(*snapshot);
                self.read_error = None;
                let last = self.tab.rows(self).len().saturating_sub(1);
                self.selected = self.selected.min(last);
            }
            Ok(Reply::Receivers(receivers)) => {
                if receivers.is_empty() {
                    self.message(Tone::Info, "No supported USB receivers found.");
                } else {
                    self.activate(view::receiver_menu(receivers));
                }
            }
            Ok(Reply::Applied {
                outcome,
                edited_macro,
            }) => {
                if let Some(path) = &outcome.backup {
                    self.last_backup = Some(path.clone());
                }
                self.message(Tone::Success, apply_label(&outcome));
                self.macro_view = edited_macro;
                if self.macro_view.is_none() {
                    self.macro_baseline = None;
                }
                self.macro_draft = None;
                self.refresh();
            }
            Ok(Reply::Macro(slot, steps)) => {
                self.macro_view = Some((slot, steps));
                self.macro_baseline = self.snapshot.clone();
                self.macro_draft = None;
                self.selected = 0;
            }
            Ok(Reply::Review(summary, task)) => self.review(summary, task),
            Ok(Reply::Notice(text)) => self.message(Tone::Success, text),
            Err(error) => {
                if refreshing || wrote {
                    // A previous snapshot can remain visible, but must not be used for writes.
                    self.read_error = Some(error.clone());
                }
                if wrote {
                    self.dialog = Some(Dialog::Message {
                        title: "WRITE STATUS",
                        text: error.clone(),
                        offset: 0,
                    });
                }
                self.message(Tone::Error, error);
            }
        }
        true
    }

    fn can_write(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.settings.is_some() && (self.demo || snapshot.can_write)
        })
    }

    fn key(&mut self, key: KeyEvent) -> bool {
        if let Some(dialog) = self.dialog.take() {
            self.dialog_key(dialog, key);
            return false;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.job.as_ref().is_some_and(|job| job.writes) {
                    return false;
                }
                if key.code == KeyCode::Esc && self.tab == Tab::Macros && self.macro_view.is_some()
                {
                    self.activate(Action::MacroList);
                } else if self.macro_draft.is_some() {
                    self.message(
                        Tone::Info,
                        "Save or discard the macro draft before quitting.",
                    );
                    self.open_tab(Tab::Macros);
                } else {
                    return true;
                }
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return self.macro_draft.is_none()
                    && !self.job.as_ref().is_some_and(|job| job.writes);
            }
            KeyCode::Tab | KeyCode::Right => self.open_tab(self.tab.next(1)),
            KeyCode::BackTab | KeyCode::Left => self.open_tab(self.tab.next(Tab::ALL.len() - 1)),
            KeyCode::Char(n @ '1'..='6') => self.open_tab(Tab::ALL[usize::from(n as u8 - b'1')]),
            KeyCode::Down | KeyCode::Char('j') => self.move_to(self.selected.saturating_add(1)),
            KeyCode::Up | KeyCode::Char('k') => self.move_to(self.selected.saturating_sub(1)),
            KeyCode::PageDown => self.move_to(self.selected.saturating_add(8)),
            KeyCode::PageUp => self.move_to(self.selected.saturating_sub(8)),
            KeyCode::Home => self.move_to(0),
            KeyCode::End => self.move_to(usize::MAX),
            KeyCode::Enter if key.kind == KeyEventKind::Press => {
                if let Some(action) = self
                    .tab
                    .rows(self)
                    .into_iter()
                    .nth(self.selected)
                    .and_then(|row| row.action)
                {
                    self.activate(action);
                }
            }
            KeyCode::Char(':') if self.job.is_none() => {
                self.activate(Action::Input(Editor::command(), String::new()));
            }
            KeyCode::Char('?') => self.dialog = Some(Dialog::Help),
            KeyCode::Char('m') => {
                if let Some((_, text)) = &self.notice {
                    self.dialog = Some(Dialog::Message {
                        title: "STATUS",
                        text: text.clone(),
                        offset: 0,
                    });
                }
            }
            KeyCode::Char('d') if !self.demo && self.macro_draft.is_none() => {
                self.spawn(Task::Discover)
            }
            KeyCode::Char('r') if key.kind == KeyEventKind::Press => self.refresh(),
            _ => {}
        }
        false
    }

    fn move_to(&mut self, index: usize) {
        self.selected = index.min(self.tab.rows(self).len().saturating_sub(1));
    }

    fn open_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.selected = 0;
    }

    fn activate(&mut self, action: Action) {
        if self.job.is_some() {
            return;
        }
        match action {
            Action::Menu(title, rows) => {
                self.dialog = Some(Dialog::Menu {
                    title,
                    rows,
                    selected: 0,
                })
            }
            Action::Input(editor, text) => {
                let cursor = text.len();
                self.dialog = Some(Dialog::Input {
                    editor,
                    text,
                    cursor,
                    error: None,
                })
            }
            Action::Setting { args, summary } => match settings_from(&args) {
                Ok(changes) => self.review(summary, Task::Settings(changes)),
                Err(error) => self.message(Tone::Error, error),
            },
            Action::Run(task) => self.spawn(task),
            Action::Confirm(summary, task) => self.review(summary, task),
            Action::Device(path) => {
                self.path = Some(path);
                self.snapshot = None;
                self.read_error = None;
                self.last_backup = None;
                self.macro_view = None;
                self.macro_baseline = None;
                self.open_tab(Tab::Overview);
                self.refresh();
            }
            Action::MacroList => {
                if self.macro_draft.is_some() {
                    self.message(
                        Tone::Info,
                        "Save or discard the macro draft before leaving this slot.",
                    );
                } else {
                    self.macro_view = None;
                    self.macro_baseline = None;
                    self.selected = 0;
                }
            }
            Action::MacroDraft(steps) => {
                self.macro_draft = Some(steps);
                self.move_to(self.selected);
            }
            Action::DiscardMacro => {
                self.macro_draft = None;
                self.move_to(self.selected);
            }
            Action::RemoveMacro(index) => {
                if let Some((_, saved)) = &self.macro_view {
                    let draft = self.macro_draft.get_or_insert_with(|| saved.clone());
                    if index < draft.len() {
                        draft.remove(index);
                    }
                    self.move_to(self.selected);
                }
            }
            Action::SaveMacro(slot) => {
                if let Some(steps) = &self.macro_draft {
                    match macros::validate_steps(steps) {
                        Ok(()) => self.review(
                            format!("Save {} actions to macro {slot:02}?", steps.len()),
                            Task::WriteMacro(slot, steps.clone()),
                        ),
                        Err(error) => self.message(Tone::Error, error.to_string()),
                    }
                }
            }
        }
    }

    fn review(&mut self, summary: String, task: Task) {
        if self.macro_draft.is_some() && !matches!(task, Task::WriteMacro(..)) {
            self.message(
                Tone::Info,
                "Save or discard the macro draft before applying other settings.",
            );
            return;
        }
        if self.demo || (self.can_write() && self.read_error.is_none()) {
            self.dialog = Some(Dialog::Review { summary, task });
        } else {
            self.message(Tone::Error, "This device is read-only or needs a refresh.");
        }
    }

    fn dialog_key(&mut self, dialog: Dialog, key: KeyEvent) {
        if key.code == KeyCode::Esc {
            return;
        }
        match dialog {
            Dialog::Help if matches!(key.code, KeyCode::Enter | KeyCode::Char('?')) => {}
            Dialog::Message {
                title,
                text,
                mut offset,
            } => {
                match key.code {
                    KeyCode::Enter => return,
                    KeyCode::Up => offset = offset.saturating_sub(1),
                    KeyCode::Down => {
                        offset = offset
                            .saturating_add(1)
                            .min(u16::try_from(text.len()).unwrap_or(u16::MAX))
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Message {
                    title,
                    text,
                    offset,
                });
            }
            Dialog::Menu {
                title,
                mut rows,
                mut selected,
            } => {
                if key.code == KeyCode::Enter
                    && key.kind == KeyEventKind::Press
                    && let Some(action) = rows.get_mut(selected).and_then(|row| row.action.take())
                {
                    self.activate(action);
                    return;
                }
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        selected = (selected + 1).min(rows.len().saturating_sub(1))
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Menu {
                    title,
                    rows,
                    selected,
                });
            }
            Dialog::Input {
                editor,
                mut text,
                mut cursor,
                mut error,
            } => {
                match key.code {
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        match editor.submit(&text, self) {
                            Ok(action) => {
                                self.activate(action);
                                return;
                            }
                            Err(reason) => error = Some(reason),
                        }
                    }
                    KeyCode::Backspace => {
                        let previous = text[..cursor]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(index, _)| index);
                        text.replace_range(previous..cursor, "");
                        cursor = previous;
                        error = None;
                    }
                    KeyCode::Delete => {
                        if let Some(c) = text[cursor..].chars().next() {
                            text.replace_range(cursor..cursor + c.len_utf8(), "");
                            error = None;
                        }
                    }
                    KeyCode::Left => {
                        cursor = text[..cursor]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(index, _)| index)
                    }
                    KeyCode::Right => {
                        cursor += text[cursor..].chars().next().map_or(0, char::len_utf8)
                    }
                    KeyCode::Home => cursor = 0,
                    KeyCode::End => cursor = text.len(),
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        text.clear();
                        cursor = 0;
                        error = None;
                    }
                    KeyCode::Char(c)
                        if c != '\n'
                            && !key
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                            && !c.is_control()
                            && text.len() + c.len_utf8() <= 12_000 =>
                    {
                        text.insert(cursor, c);
                        cursor += c.len_utf8();
                        error = None;
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Input {
                    editor,
                    text,
                    cursor,
                    error,
                });
            }
            Dialog::Review { task, .. }
                if key.code == KeyCode::Char('a') && key.kind == KeyEventKind::Press =>
            {
                self.spawn(task)
            }
            dialog => self.dialog = Some(dialog),
        }
    }

    fn simulate(&mut self, task: &Task) -> bool {
        match task {
            Task::Settings(changes) => {
                if let Some(snapshot) = &mut self.snapshot {
                    apply_demo(snapshot, *changes);
                }
                self.message(Tone::Success, "Applied in demo mode.");
            }
            Task::ReadMacro(slot) => {
                self.macro_view = Some((*slot, self.demo_macros[usize::from(*slot - 1)].clone()));
                self.selected = 0;
            }
            Task::WriteMacro(slot, steps) => {
                self.demo_macros[usize::from(*slot - 1)].clone_from(steps);
                self.macro_view = Some((*slot, steps.clone()));
                self.macro_draft = None;
                self.message(Tone::Success, "Macro saved in demo mode.");
            }
            Task::ReadMacroFile(..) | Task::Export(..) => return false,
            _ => self.message(Tone::Info, "This operation needs a connected device."),
        }
        true
    }
}

fn settings_from(args: &str) -> Result<Changes, String> {
    let args = args.trim();
    let args = args.strip_prefix("set ").unwrap_or(args);
    SetOptions::try_parse_from(std::iter::once("set").chain(args.split_whitespace()))
        .map_err(|error| error.to_string())?
        .changes()
        .map_err(|error| error.to_string())
}

fn apply_demo(snapshot: &mut Snapshot, changes: Changes) {
    snapshot.profile = changes.profile.or(snapshot.profile);
    snapshot.long_range = changes.long_range.or(snapshot.long_range);
    let Some(settings) = &mut snapshot.settings else {
        return;
    };
    settings.polling_hz = changes.polling_hz.or(settings.polling_hz);
    if let Some(count) = changes.stage_count.filter(|count| (1..=8).contains(count)) {
        settings
            .dpi_stages
            .resize_with(usize::from(count), || DpiStage {
                x: 800,
                y: 800,
                color: "#FFFFFF".into(),
            });
    }
    settings.active_stage = changes
        .active_stage
        .unwrap_or(settings.active_stage)
        .clamp(1, settings.dpi_stages.len() as u8);
    if let Some(dpi) = changes.dpi
        && let Some(stage) = dpi
            .stage
            .checked_sub(1)
            .and_then(|index| settings.dpi_stages.get_mut(usize::from(index)))
    {
        if let Some([x, y]) = dpi.values {
            stage.x = x;
            stage.y = y;
        }
        if let Some([r, g, b]) = dpi.color {
            stage.color = format!("#{r:02X}{g:02X}{b:02X}");
        }
    }
    settings.debounce_ms = changes.debounce_ms.unwrap_or(settings.debounce_ms);
    settings.sleep_seconds = changes.sleep_seconds.unwrap_or(settings.sleep_seconds);
    settings.sensor_mode = changes.sensor_mode.unwrap_or(settings.sensor_mode);
    settings.sensor_sleep_enabled = changes
        .sensor_sleep_enabled
        .or(changes.sleep_seconds.map(|_| true))
        .or(settings.sensor_sleep_enabled);
    settings.motion_sync = changes.motion_sync.or(settings.motion_sync);
    settings.angle_snap = changes.angle_snap.or(settings.angle_snap);
    settings.ripple_control = changes.ripple_control.or(settings.ripple_control);
    settings.rotation = changes.rotation.or(settings.rotation);
    settings.dpi_light = changes.dpi_light.or(settings.dpi_light);
    if let Some(edit) = changes.button
        && let Some(buttons) = &mut settings.buttons
    {
        let index = match edit.button {
            Button::Left => 0,
            Button::Right => 1,
            Button::Middle => 2,
            Button::Back => 3,
            Button::Forward => 4,
            Button::Bottom => 5,
        };
        buttons[index] = edit.action;
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn press(screen: &mut Screen, code: KeyCode) {
        assert!(!screen.key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    #[test]
    fn stage_selection_requires_a_separate_apply_key() {
        let mut screen = Screen::new(true, None);
        press(&mut screen, KeyCode::Char('2'));
        press(&mut screen, KeyCode::Enter);
        press(&mut screen, KeyCode::Enter);
        assert!(matches!(screen.dialog, Some(Dialog::Review { .. })));
        press(&mut screen, KeyCode::Enter);
        assert_eq!(
            screen
                .snapshot
                .as_ref()
                .unwrap()
                .settings
                .as_ref()
                .unwrap()
                .active_stage,
            2
        );
        press(&mut screen, KeyCode::Char('a'));
        assert_eq!(
            screen
                .snapshot
                .as_ref()
                .unwrap()
                .settings
                .as_ref()
                .unwrap()
                .active_stage,
            1
        );
        assert!(screen.dialog.is_none());
    }

    #[test]
    fn macro_actions_can_be_drafted_in_the_editor() {
        let mut screen = Screen::new(true, None);
        press(&mut screen, KeyCode::Char('5'));
        press(&mut screen, KeyCode::Enter);
        screen.move_to(2);
        press(&mut screen, KeyCode::Enter);
        press(&mut screen, KeyCode::Enter);
        assert_eq!(screen.macro_draft.as_ref().unwrap().len(), 1);
        screen.move_to(3);
        press(&mut screen, KeyCode::Enter);
        assert!(
            screen.dialog.is_none(),
            "must reject a macro that leaves a key down"
        );
        screen.move_to(2);
        press(&mut screen, KeyCode::Enter);
        screen.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        for ch in "key_up 4 10".chars() {
            press(&mut screen, KeyCode::Char(ch));
        }
        press(&mut screen, KeyCode::Enter);
        screen.move_to(3);
        press(&mut screen, KeyCode::Enter);
        assert!(screen.demo_macros[0].is_empty());
        press(&mut screen, KeyCode::Char('a'));
        assert_eq!(screen.demo_macros[0].len(), 2);
        assert!(screen.macro_draft.is_none());
    }

    #[test]
    fn renders_all_pages_at_wide_and_compact_sizes() {
        let mut screen = Screen::new(true, None);
        for (width, height) in [(106, 25), (45, 11)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for (tab, label) in Tab::ALL.into_iter().zip([
                "73%",
                "Active stage",
                "Polling rate",
                "left",
                "Slot 01",
                "Onboard profile",
            ]) {
                screen.open_tab(tab);
                terminal.draw(|frame| view::draw(frame, &screen)).unwrap();
                let contents: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect();
                assert!(
                    contents.contains(label),
                    "{label} missing at {width} columns"
                );
            }
        }
    }
}
