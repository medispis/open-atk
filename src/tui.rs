use std::io::{self, IsTerminal};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use open_atk::{ApplyOutcome, Changes, Error, Settings, Snapshot, WRITABLE_RATES, transport};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Tabs, Wrap};
use ratatui::{DefaultTerminal, Frame};

use crate::{
    apply_label, battery_label, extra_lines, identity_label, performance_lines, receiver_label,
    set::SetOptions,
};

const TABS: [&str; 4] = ["Overview", "DPI", "Performance", "Controls"];
const CONTROLS: usize = TABS.len() - 1;

pub fn run(demo: bool, path: Option<String>) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "the TUI needs a terminal; use `open-atk status`",
        ));
    }

    let mut terminal = ratatui::try_init()?;
    let result = run_loop(&mut terminal, demo, path);
    let restore = ratatui::try_restore();
    result.and(restore)
}

fn run_loop(terminal: &mut DefaultTerminal, demo: bool, path: Option<String>) -> io::Result<()> {
    let mut screen = Screen::new(demo, path);
    let mut redraw = true;
    loop {
        if screen.receive() || redraw {
            terminal.draw(|frame| screen.draw(frame))?;
            redraw = false;
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let key = match event::read()? {
            Event::Resize(_, _) => {
                redraw = true;
                continue;
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            _ => continue,
        };
        if screen.command.is_some() {
            screen.command_key(key.code, key.modifiers);
            redraw = true;
            continue;
        }
        match key.code {
            KeyCode::Char('q') => {
                if screen.can_quit() {
                    return Ok(());
                }
            }
            KeyCode::Esc if screen.applying() => {}
            KeyCode::Esc if screen.review => screen.review = false,
            KeyCode::Esc if screen.has_draft() => screen.discard(),
            KeyCode::Esc => return Ok(()),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if screen.can_quit() {
                    return Ok(());
                }
            }
            KeyCode::Tab | KeyCode::Right => screen.change_tab(1),
            KeyCode::BackTab | KeyCode::Left => screen.change_tab(TABS.len() - 1),
            KeyCode::Up => screen.scroll = screen.scroll.saturating_sub(1),
            KeyCode::Down => screen.scroll = screen.scroll.saturating_add(1),
            KeyCode::Char('r') if key.kind == KeyEventKind::Press => screen.refresh(),
            KeyCode::Char('[') if screen.tab == CONTROLS => screen.stage(false),
            KeyCode::Char(']') if screen.tab == CONTROLS => screen.stage(true),
            KeyCode::Char('-') if screen.tab == CONTROLS => screen.rate(false),
            KeyCode::Char('+') if screen.tab == CONTROLS => screen.rate(true),
            KeyCode::Char(':')
                if screen.tab == CONTROLS
                    && !screen.demo
                    && screen.editable().is_some()
                    && !screen.has_draft() =>
            {
                screen.command = Some(String::new());
                screen.scroll = 0;
            }
            KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                screen.review();
            }
            KeyCode::Enter if screen.review && key.kind == KeyEventKind::Press => screen.apply(),
            _ => continue,
        }
        redraw = true;
    }
}

enum Pending {
    Read(Receiver<Result<Snapshot, Error>>),
    Apply(Receiver<Result<ApplyOutcome, Error>>),
}

struct Screen {
    demo: bool,
    path: Option<String>,
    tab: usize,
    scroll: u16,
    result: Option<Result<Snapshot, Error>>,
    pending: Option<Pending>,
    draft: Changes,
    review: bool,
    needs_refresh: bool,
    notice: Option<String>,
    command: Option<String>,
    staged_command: Option<String>,
}

impl Screen {
    fn new(demo: bool, path: Option<String>) -> Self {
        let mut screen = Self {
            demo,
            path,
            tab: 0,
            scroll: 0,
            result: None,
            pending: None,
            draft: Changes::default(),
            review: false,
            needs_refresh: false,
            notice: None,
            command: None,
            staged_command: None,
        };
        screen.refresh();
        screen
    }

    fn refresh(&mut self) {
        if self.pending.is_some() {
            return;
        }
        if self.has_draft() {
            self.tab = CONTROLS;
            self.notice = Some("Press Esc to discard staged changes before refreshing.".into());
            return;
        }
        self.needs_refresh = false;
        self.notice = None;
        self.scroll = 0;
        if self.demo {
            self.result.get_or_insert_with(|| Ok(Snapshot::demo()));
        } else {
            let (send, receive) = mpsc::channel();
            let path = self.path.clone();
            thread::spawn(move || {
                let _ = send.send(transport::read_snapshot(path.as_deref()));
            });
            self.result = None;
            self.pending = Some(Pending::Read(receive));
        }
    }

    fn receive(&mut self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        let mut refresh = false;
        match pending {
            Pending::Read(channel) => match channel.try_recv() {
                Ok(result) => self.result = Some(result),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {}
            },
            Pending::Apply(channel) => match channel.try_recv() {
                Ok(result) => {
                    refresh = result.is_ok() && self.staged_command.is_some();
                    self.finish_apply(result);
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    self.needs_refresh = true;
                    self.notice = Some("Write status unavailable. Refresh before retrying.".into());
                }
            },
        }
        self.pending = None;
        if refresh {
            let notice = self.notice.take();
            self.refresh();
            self.notice = notice;
        }
        true
    }

    fn change_tab(&mut self, step: usize) {
        if self.review || self.applying() {
            return;
        }
        self.tab = (self.tab + step) % TABS.len();
        self.scroll = 0;
    }

    fn applying(&self) -> bool {
        matches!(self.pending, Some(Pending::Apply(_)))
    }

    fn has_draft(&self) -> bool {
        self.draft != Changes::default()
    }

    fn discard(&mut self) {
        self.draft = Changes::default();
        self.staged_command = None;
    }

    fn command_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let Some(command) = &mut self.command else {
            return;
        };
        match code {
            KeyCode::Esc => self.command = None,
            KeyCode::Backspace => {
                command.pop();
            }
            KeyCode::Char(c)
                if c.is_ascii()
                    && !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && command.len() < 512 =>
            {
                command.push(c)
            }
            KeyCode::Enter => {
                let Some(command) = self.command.take() else {
                    return;
                };
                let arguments = command.strip_prefix("set ").unwrap_or(&command);
                let options = SetOptions::try_parse_from(
                    std::iter::once("set").chain(arguments.split_whitespace()),
                )
                .map_err(|error| error.to_string())
                .and_then(|options| options.changes().map_err(|error| error.to_string()));
                match options {
                    Ok(changes) => {
                        self.draft = changes;
                        self.staged_command = Some(arguments.into());
                        self.notice = None;
                        self.review();
                    }
                    Err(error) => self.notice = Some(error),
                }
            }
            _ => {}
        }
    }

    fn can_quit(&mut self) -> bool {
        if self.has_draft() && !self.applying() {
            self.tab = CONTROLS;
            self.scroll = 0;
            self.notice = Some("Press Esc to discard staged changes before quitting.".into());
        }
        !self.has_draft() && !self.applying()
    }

    fn editable(&self) -> Option<&Settings> {
        let Some(Ok(snapshot)) = &self.result else {
            return None;
        };
        if self.pending.is_some() || self.needs_refresh || self.review {
            return None;
        }
        if self.demo || snapshot.can_write {
            return snapshot.settings.as_ref();
        }
        None
    }

    fn stage(&mut self, increase: bool) {
        if self.staged_command.is_some() {
            return;
        }
        let Some(settings) = self.editable() else {
            return;
        };
        let current = settings.active_stage;
        let count = settings.dpi_stages.len() as u8;
        let draft = self.draft.active_stage.unwrap_or(current);
        let next = if increase {
            draft.saturating_add(1).min(count)
        } else {
            draft.saturating_sub(1).max(1)
        };
        self.draft.active_stage = (next != current).then_some(next);
        self.notice = None;
    }

    fn rate(&mut self, increase: bool) {
        if self.staged_command.is_some() {
            return;
        }
        let Some(settings) = self.editable() else {
            return;
        };
        let Some(current) = settings
            .polling_hz
            .filter(|rate| WRITABLE_RATES.contains(rate))
        else {
            self.notice = Some("The current rate cannot be restored by open-atk.".into());
            return;
        };
        let options = &WRITABLE_RATES;
        let staged = self.draft.polling_hz.unwrap_or(current);
        let Some(index) = options.iter().position(|&rate| rate == staged) else {
            return;
        };
        let next = options[(index + if increase { 1 } else { options.len() - 1 }) % options.len()];
        self.draft.polling_hz = (next != current).then_some(next);
        self.notice = None;
    }

    fn review(&mut self) {
        if self.has_draft() && self.editable().is_some() {
            self.tab = CONTROLS;
            self.scroll = 0;
            self.review = true;
        }
    }

    fn apply(&mut self) {
        self.review = false;
        let Some(Ok(snapshot)) = &self.result else {
            return;
        };
        let Some(settings) = snapshot.settings.as_ref() else {
            return;
        };
        if self.demo {
            self.finish_apply(Ok(ApplyOutcome {
                changed: true,
                backup: None,
                active_stage: Some(self.draft.active_stage.unwrap_or(settings.active_stage)),
                polling_hz: self.draft.polling_hz.or(settings.polling_hz),
                verified_blocks: Vec::new(),
                profile: None,
            }));
            return;
        }

        let (send, receive) = mpsc::channel();
        let baseline = snapshot.clone();
        let draft = self.draft;
        thread::spawn(move || {
            let _ = send.send(transport::apply(
                Some(&baseline.receiver.path),
                Some(&baseline),
                draft,
            ));
        });
        self.pending = Some(Pending::Apply(receive));
    }

    fn finish_apply(&mut self, result: Result<ApplyOutcome, Error>) {
        match result {
            Ok(outcome) => {
                if let Some(Ok(snapshot)) = &mut self.result
                    && let Some(settings) = &mut snapshot.settings
                    && let Some(stage) = outcome.active_stage
                {
                    settings.active_stage = stage;
                    settings.polling_hz = outcome.polling_hz;
                }
                self.discard();
                self.notice = Some(if self.demo {
                    "Applied to the demo device.".into()
                } else {
                    apply_label(&outcome)
                });
            }
            Err(error) => {
                self.needs_refresh = true;
                self.notice = Some(format!("{error}. Press Esc to discard the draft, then r."));
            }
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [title, tabs, content, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let mode = if self.demo {
            "DEMO"
        } else if matches!(&self.result, Some(Ok(snapshot)) if snapshot.can_write) {
            "CONNECTED"
        } else {
            "READ ONLY"
        };
        frame.render_widget(Line::from(format!("open-atk · ATK X1 2.0 · {mode}")), title);
        frame.render_widget(
            Tabs::new(TABS)
                .select(self.tab)
                .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
            tabs,
        );
        let block = Block::bordered().title(TABS[self.tab]);
        let inner = block.inner(content);
        let paragraph = Paragraph::new(self.lines()).wrap(Wrap { trim: true });
        let max_scroll = paragraph
            .line_count(inner.width)
            .saturating_sub(usize::from(inner.height));
        self.scroll = self
            .scroll
            .min(u16::try_from(max_scroll).unwrap_or(u16::MAX));
        frame.render_widget(paragraph.scroll((self.scroll, 0)).block(block), content);
        frame.render_widget(
            Line::from("Tab: section  ↑↓: scroll  r: refresh  q: quit"),
            footer,
        );
    }

    fn lines(&self) -> Vec<Line<'static>> {
        let snapshot = match &self.result {
            Some(Ok(snapshot)) => snapshot,
            Some(Err(error)) => return vec![Line::from(error.to_string())],
            None if self.pending.is_some() => return vec![Line::from("Reading receiver…")],
            None => return vec![Line::from("Receiver read failed. Press r to retry.")],
        };

        if self.tab == 0 {
            let mut lines = vec![
                Line::from(format!("Receiver: {}", receiver_label(&snapshot.receiver))),
                Line::from(format!("Battery: {}", battery_label(snapshot))),
            ];
            if !self.demo {
                lines.push(Line::from(identity_label(snapshot)));
            }
            if let Some(profile) = snapshot.profile {
                lines.push(Line::from(format!("Onboard profile: {profile}")));
            }
            if let Some(enabled) = snapshot.long_range {
                lines.push(Line::from(format!(
                    "Long-range mode: {}",
                    if enabled { "on" } else { "off" }
                )));
            }
            return lines;
        }
        let Some(settings) = &snapshot.settings else {
            let reason = snapshot
                .settings_error
                .as_deref()
                .unwrap_or("unknown error");
            return vec![Line::from(format!("Settings unavailable: {reason}"))];
        };
        if self.tab == 1 {
            return settings
                .dpi_stages
                .iter()
                .enumerate()
                .map(|(index, stage)| {
                    let number = index + 1;
                    let active = if number == usize::from(settings.active_stage) {
                        " · active"
                    } else {
                        ""
                    };
                    Line::from(format!(
                        "{number}: {} × {} DPI ({}){active}",
                        stage.x, stage.y, stage.color
                    ))
                })
                .collect();
        }
        if self.tab == CONTROLS {
            return self.controls(snapshot, settings);
        }
        performance_lines(settings)
            .into_iter()
            .chain(extra_lines(settings))
            .map(Line::from)
            .collect()
    }

    fn controls(&self, snapshot: &Snapshot, settings: &Settings) -> Vec<Line<'static>> {
        if !self.demo && !snapshot.can_write {
            return vec![Line::from(
                "Writes are not verified for this mouse and firmware.",
            )];
        }
        if let Some(command) = &self.command {
            return vec![
                Line::from("Enter a set command, for example --dpi-stage 2 --dpi 800x850."),
                Line::from("Enter: review · Esc: cancel · Type --help for available options."),
                Line::from(format!(": {command}")),
            ];
        }
        let mut lines = vec![
            Line::from(match self.draft.active_stage {
                Some(stage) => format!("DPI stage: {} → {stage}", settings.active_stage),
                None => format!("DPI stage: {}", settings.active_stage),
            }),
            Line::from({
                let current = settings
                    .polling_hz
                    .map_or_else(|| "unknown".into(), |rate| format!("{rate} Hz"));
                match self.draft.polling_hz {
                    Some(rate) => format!("Polling rate: {current} → {rate} Hz"),
                    None => format!("Polling rate: {current}"),
                }
            }),
            Line::default(),
        ];
        let help = if self.applying() {
            "Applying and reading back settings…"
        } else if self.review {
            "Enter: confirm Apply  Esc: cancel review"
        } else if self.needs_refresh {
            "Displayed values may be stale."
        } else {
            "[ / ]: stage  - / +: polling  :: other settings  Ctrl+S: review  Esc: discard"
        };
        if let Some(staged) = &self.staged_command {
            lines.push(Line::from(format!("Staged command: {staged}")));
        }
        lines.push(Line::from(help));
        if let Some(notice) = &self.notice {
            lines.push(Line::from(notice.clone()));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    #[test]
    fn demo_renders_values_when_switching_sections() {
        let mut screen = Screen::new(true, None);
        let mut terminal = Terminal::new(TestBackend::new(72, 12)).unwrap();
        for label in ["Battery: 73%", "1600 × 1600 DPI", "Polling rate: 1000 Hz"] {
            terminal.draw(|frame| screen.draw(frame)).unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(text.contains(label), "missing {label}");
            screen.change_tab(1);
        }
    }

    #[test]
    fn demo_apply_keeps_changes_staged_until_confirmation() {
        let mut screen = Screen::new(true, None);
        screen.stage(false);
        screen.rate(false);
        let settings = screen.editable().unwrap();
        assert_eq!(settings.active_stage, 2);
        assert_eq!(settings.polling_hz, Some(1000));
        assert!(!screen.can_quit());
        screen.review();
        assert!(screen.review);
        screen.apply();
        let settings = screen.editable().unwrap();
        assert_eq!(settings.active_stage, 1);
        assert_eq!(settings.polling_hz, Some(500));
        assert!(!screen.has_draft());
    }
}
