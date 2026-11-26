//! Pure TUI state machine: `update` performs no I/O.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::Finding;
use crate::report::Report;

pub const AUTO_REFRESH: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Worktrees,
    Findings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    Tab,
    Refresh,
    Help,
    Filter,
    Char(char),
    Backspace,
    Enter,
    Esc,
    Quit,
}

#[derive(Clone, Debug)]
pub enum Event {
    Input(Input),
    ScanDone(Result<Arc<Report>, String>),
    /// Periodic tick with the number of abandoned collectors still running.
    Tick {
        abandoned: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    StartScan,
    Quit,
}

#[derive(Debug)]
pub struct App {
    pub report: Option<Arc<Report>>,
    pub error: Option<String>,
    pub scanning: bool,
    pub last_completed: Option<Instant>,
    pub focus: Pane,
    pub selected_finding: Option<String>,
    pub selected_worktree: Option<String>,
    pub filter: String,
    pub editing_filter: bool,
    pub help: bool,
    pub pending_refresh: bool,
    pub blocked: bool,
}

impl App {
    pub fn new() -> Self {
        Self {
            report: None,
            error: None,
            scanning: false,
            last_completed: None,
            focus: Pane::Findings,
            selected_finding: None,
            selected_worktree: None,
            filter: String::new(),
            editing_filter: false,
            help: false,
            pending_refresh: false,
            blocked: false,
        }
    }

    /// Findings matching the filter, in report order.
    pub fn visible_findings(&self) -> Vec<&Finding> {
        let Some(r) = &self.report else {
            return Vec::new();
        };
        let needle = self.filter.to_lowercase();
        r.findings
            .iter()
            .filter(|f| {
                needle.is_empty()
                    || f.code.as_str().to_lowercase().contains(&needle)
                    || f.worktree_ids
                        .iter()
                        .any(|w| w.0.to_lowercase().contains(&needle))
                    || f.resource
                        .as_ref()
                        .is_some_and(|r| r.to_string().to_lowercase().contains(&needle))
            })
            .collect()
    }

    pub fn selected(&self) -> Option<&Finding> {
        let visible = self.visible_findings();
        let key = self.selected_finding.as_ref()?;
        visible.into_iter().find(|f| &f.key() == key)
    }

    fn worktree_ids(&self) -> Vec<String> {
        self.report
            .as_ref()
            .map(|r| r.worktrees.iter().map(|w| w.id.0.clone()).collect())
            .unwrap_or_default()
    }

    fn move_selection(&mut self, delta: isize) {
        match self.focus {
            Pane::Findings => {
                let keys: Vec<String> = self.visible_findings().iter().map(|f| f.key()).collect();
                self.selected_finding = step(&keys, self.selected_finding.as_ref(), delta);
            }
            Pane::Worktrees => {
                let ids = self.worktree_ids();
                self.selected_worktree = step(&ids, self.selected_worktree.as_ref(), delta);
            }
        }
    }

    /// Keep the selection on the same stable key, or the first row if gone.
    fn reconcile(&mut self) {
        let keys: Vec<String> = self.visible_findings().iter().map(|f| f.key()).collect();
        if !self
            .selected_finding
            .as_ref()
            .is_some_and(|k| keys.contains(k))
        {
            self.selected_finding = keys.first().cloned();
        }
        let ids = self.worktree_ids();
        if !self
            .selected_worktree
            .as_ref()
            .is_some_and(|k| ids.contains(k))
        {
            self.selected_worktree = ids.first().cloned();
        }
    }

    fn request_scan(&mut self) -> Effect {
        if self.scanning || self.blocked {
            self.pending_refresh = true;
            Effect::None
        } else {
            self.scanning = true;
            Effect::StartScan
        }
    }

    pub fn update(&mut self, event: Event, now: Instant) -> Effect {
        match event {
            Event::ScanDone(result) => {
                self.scanning = false;
                self.last_completed = Some(now);
                match result {
                    Ok(r) => {
                        self.report = Some(r);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                self.reconcile();
                if std::mem::take(&mut self.pending_refresh) {
                    return self.request_scan();
                }
                Effect::None
            }
            Event::Tick { abandoned } => {
                self.blocked = abandoned > 0;
                let due = self
                    .last_completed
                    .is_none_or(|t| now.duration_since(t) >= AUTO_REFRESH);
                if !self.scanning && !self.blocked && (due || self.pending_refresh) {
                    self.pending_refresh = false;
                    return self.request_scan();
                }
                Effect::None
            }
            Event::Input(input) => self.input(input),
        }
    }

    fn input(&mut self, input: Input) -> Effect {
        if self.editing_filter {
            match input {
                Input::Char(c) => self.filter.push(c),
                Input::Backspace => {
                    self.filter.pop();
                }
                Input::Enter => self.editing_filter = false,
                Input::Esc => {
                    self.filter.clear();
                    self.editing_filter = false;
                }
                Input::Quit => return Effect::Quit,
                _ => {}
            }
            self.reconcile();
            return Effect::None;
        }
        if self.help {
            self.help = !matches!(
                input,
                Input::Help | Input::Esc | Input::Enter | Input::Char(_)
            );
            return if input == Input::Quit {
                Effect::Quit
            } else {
                Effect::None
            };
        }
        match input {
            Input::Up => self.move_selection(-1),
            Input::Down => self.move_selection(1),
            Input::Tab => {
                self.focus = match self.focus {
                    Pane::Findings => Pane::Worktrees,
                    Pane::Worktrees => Pane::Findings,
                }
            }
            Input::Refresh => return self.request_scan(),
            Input::Help => self.help = true,
            Input::Filter => self.editing_filter = true,
            Input::Esc => {
                self.filter.clear();
                self.reconcile();
            }
            Input::Quit => return Effect::Quit,
            Input::Char(_) | Input::Backspace | Input::Enter => {}
        }
        Effect::None
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

fn step(keys: &[String], current: Option<&String>, delta: isize) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let index = current
        .and_then(|c| keys.iter().position(|k| k == c))
        .unwrap_or(0) as isize;
    let next = (index + delta).clamp(0, keys.len() as isize - 1) as usize;
    Some(keys[next].clone())
}
