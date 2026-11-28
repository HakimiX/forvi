//! Pure TUI state machine: `update` performs no I/O.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::{Finding, Severity};
use crate::report::{Report, WorktreeRow};

pub const AUTO_REFRESH: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Worktrees,
    Findings,
    Details,
}

impl Pane {
    fn next(self) -> Self {
        match self {
            Self::Worktrees => Self::Findings,
            Self::Findings => Self::Details,
            Self::Details => Self::Worktrees,
        }
    }
    fn prev(self) -> Self {
        match self {
            Self::Worktrees => Self::Details,
            Self::Findings => Self::Worktrees,
            Self::Details => Self::Findings,
        }
    }
}

/// What the Details pane describes: the selection of the last list pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Worktree,
    Finding,
}

/// Minimum severity shown in the Findings pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeverityFilter {
    All,
    Warnings,
    Errors,
}

impl SeverityFilter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Warnings,
            Self::Warnings => Self::Errors,
            Self::Errors => Self::All,
        }
    }
    fn admits(self, s: Severity) -> bool {
        match self {
            Self::All => true,
            Self::Warnings => s >= Severity::Warning,
            Self::Errors => s == Severity::Error,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Warnings => "warnings+",
            Self::Errors => "errors",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    PageUp,
    PageDown,
    Top,
    Bottom,
    NextPane,
    PrevPane,
    Left,
    Right,
    Focus(Pane),
    Refresh,
    Help,
    Filter,
    Severity,
    Char(char),
    Backspace,
    Enter,
    Esc,
    Quit,
    /// A click on a pane; `row` is the absolute index of a clicked list row.
    Click {
        pane: Pane,
        row: Option<usize>,
    },
    /// Mouse wheel over a pane.
    Scroll {
        pane: Pane,
        delta: isize,
    },
}

/// A scan that could not produce a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// `FatalError::kind`, e.g. `config_not_found`.
    pub kind: &'static str,
    pub message: String,
}

#[derive(Clone, Debug)]
pub enum Event {
    Input(Input),
    ScanDone(Result<Arc<Report>, Failure>),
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

/// Visible rows of each pane and the Details content height, measured from
/// the layout before each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewport {
    pub worktrees: usize,
    pub findings: usize,
    pub details: usize,
    pub details_content: usize,
}

#[derive(Debug)]
pub struct App {
    pub report: Option<Arc<Report>>,
    pub error: Option<Failure>,
    pub scanning: bool,
    pub last_completed: Option<Instant>,
    pub focus: Pane,
    pub subject: Subject,
    pub selected_finding: Option<String>,
    pub selected_worktree: Option<String>,
    pub filter: String,
    pub editing_filter: bool,
    pub severity: SeverityFilter,
    pub help: bool,
    pub pending_refresh: bool,
    pub blocked: bool,
    /// First visible row of each list, kept so the selection stays visible.
    pub worktree_offset: usize,
    pub finding_offset: usize,
    pub detail_scroll: usize,
    pub viewport: Viewport,
    /// Start of the session, for animation frames.
    pub born: Instant,
}

impl App {
    pub fn new() -> Self {
        Self {
            report: None,
            error: None,
            scanning: false,
            last_completed: None,
            focus: Pane::Worktrees,
            subject: Subject::Worktree,
            selected_finding: None,
            selected_worktree: None,
            filter: String::new(),
            editing_filter: false,
            severity: SeverityFilter::All,
            help: false,
            pending_refresh: false,
            blocked: false,
            worktree_offset: 0,
            finding_offset: 0,
            detail_scroll: 0,
            viewport: Viewport::default(),
            born: Instant::now(),
        }
    }

    /// Findings matching the severity filter and text filter, in report order.
    pub fn visible_findings(&self) -> Vec<&Finding> {
        let Some(r) = &self.report else {
            return Vec::new();
        };
        let needle = self.filter.to_lowercase();
        r.findings
            .iter()
            .filter(|f| self.severity.admits(f.severity))
            .filter(|f| {
                needle.is_empty()
                    || f.code.as_str().to_lowercase().contains(&needle)
                    || super::labels::title(f.code)
                        .to_lowercase()
                        .contains(&needle)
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
        let key = self.selected_finding.as_ref()?;
        self.visible_findings()
            .into_iter()
            .find(|f| &f.key() == key)
    }

    pub fn selected_worktree_row(&self) -> Option<&WorktreeRow> {
        let id = self.selected_worktree.as_ref()?;
        self.report
            .as_ref()?
            .worktrees
            .iter()
            .find(|w| &w.id.0 == id)
    }

    pub fn selected_finding_index(&self) -> Option<usize> {
        let key = self.selected_finding.as_ref()?;
        self.visible_findings().iter().position(|f| &f.key() == key)
    }

    pub fn selected_worktree_index(&self) -> Option<usize> {
        let id = self.selected_worktree.as_ref()?;
        self.worktree_ids().iter().position(|w| w == id)
    }

    fn worktree_ids(&self) -> Vec<String> {
        self.report
            .as_ref()
            .map(|r| r.worktrees.iter().map(|w| w.id.0.clone()).collect())
            .unwrap_or_default()
    }

    fn finding_keys(&self) -> Vec<String> {
        self.visible_findings().iter().map(|f| f.key()).collect()
    }

    fn move_in(&mut self, pane: Pane, delta: isize) {
        match pane {
            Pane::Findings => {
                let keys = self.finding_keys();
                let next = step(&keys, self.selected_finding.as_ref(), delta);
                if next != self.selected_finding {
                    self.detail_scroll = 0;
                }
                self.selected_finding = next;
                if self.selected_finding.is_some() {
                    self.subject = Subject::Finding;
                }
            }
            Pane::Worktrees => {
                let ids = self.worktree_ids();
                let next = step(&ids, self.selected_worktree.as_ref(), delta);
                if next != self.selected_worktree {
                    self.detail_scroll = 0;
                }
                self.selected_worktree = next;
                self.subject = Subject::Worktree;
            }
            Pane::Details => {
                self.detail_scroll = (self.detail_scroll as isize + delta).max(0) as usize;
                self.clamp_scroll();
            }
        }
    }

    fn select_index(&mut self, pane: Pane, index: usize) {
        match pane {
            Pane::Findings => {
                let keys = self.finding_keys();
                if let Some(k) = keys.get(index) {
                    if Some(k) != self.selected_finding.as_ref() {
                        self.detail_scroll = 0;
                    }
                    self.selected_finding = Some(k.clone());
                    self.subject = Subject::Finding;
                }
            }
            Pane::Worktrees => {
                let ids = self.worktree_ids();
                if let Some(id) = ids.get(index) {
                    if Some(id) != self.selected_worktree.as_ref() {
                        self.detail_scroll = 0;
                    }
                    self.selected_worktree = Some(id.clone());
                    self.subject = Subject::Worktree;
                }
            }
            Pane::Details => {}
        }
    }

    fn focus_pane(&mut self, pane: Pane) {
        self.focus = pane;
        match pane {
            Pane::Worktrees => self.subject = Subject::Worktree,
            Pane::Findings if self.selected_finding.is_some() => self.subject = Subject::Finding,
            _ => {}
        }
    }

    fn page(&self, pane: Pane) -> isize {
        let rows = match pane {
            Pane::Worktrees => self.viewport.worktrees,
            Pane::Findings => self.viewport.findings,
            Pane::Details => self.viewport.details,
        };
        rows.saturating_sub(1).max(1) as isize
    }

    /// Record the measured viewport and keep each selection visible.
    pub fn sync_viewport(&mut self, vp: Viewport) {
        self.viewport = vp;
        if let Some(i) = self.selected_worktree_index() {
            self.worktree_offset = follow(self.worktree_offset, i, vp.worktrees);
        }
        let len = self.worktree_ids().len();
        self.worktree_offset = self.worktree_offset.min(len.saturating_sub(vp.worktrees));
        if let Some(i) = self.selected_finding_index() {
            self.finding_offset = follow(self.finding_offset, i, vp.findings);
        }
        let len = self.finding_keys().len();
        self.finding_offset = self.finding_offset.min(len.saturating_sub(vp.findings));
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let max = self
            .viewport
            .details_content
            .saturating_sub(self.viewport.details);
        self.detail_scroll = self.detail_scroll.min(max);
    }

    /// Keep the selection on the same stable key, or the first row if gone.
    fn reconcile(&mut self) {
        let keys = self.finding_keys();
        if !self
            .selected_finding
            .as_ref()
            .is_some_and(|k| keys.contains(k))
        {
            self.selected_finding = keys.first().cloned();
        }
        if self.selected_finding.is_none() && self.subject == Subject::Finding {
            self.subject = Subject::Worktree;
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
                Input::Enter | Input::Up | Input::Down => self.editing_filter = false,
                Input::Esc => {
                    self.filter.clear();
                    self.editing_filter = false;
                }
                Input::Quit => return Effect::Quit,
                Input::Click { .. } | Input::Scroll { .. } => {
                    self.editing_filter = false;
                    return self.input(input);
                }
                _ => {}
            }
            self.finding_offset = 0;
            self.reconcile();
            return Effect::None;
        }
        if self.help {
            if input == Input::Quit {
                return Effect::Quit;
            }
            if !matches!(input, Input::Scroll { .. }) {
                self.help = false;
            }
            return Effect::None;
        }
        match input {
            Input::Up => self.move_in(self.focus, -1),
            Input::Down => self.move_in(self.focus, 1),
            Input::PageUp => self.move_in(self.focus, -self.page(self.focus)),
            Input::PageDown => self.move_in(self.focus, self.page(self.focus)),
            Input::Top => self.move_in(self.focus, isize::MIN / 2),
            Input::Bottom => self.move_in(self.focus, isize::MAX / 2),
            Input::NextPane => self.focus_pane(self.focus.next()),
            Input::PrevPane => self.focus_pane(self.focus.prev()),
            Input::Left => {
                if self.focus == Pane::Details {
                    self.focus_pane(match self.subject {
                        Subject::Worktree => Pane::Worktrees,
                        Subject::Finding => Pane::Findings,
                    });
                }
            }
            Input::Right | Input::Enter => {
                if self.focus != Pane::Details {
                    self.focus_pane(self.focus);
                    self.focus = Pane::Details;
                }
            }
            Input::Focus(p) => self.focus_pane(p),
            Input::Click { pane, row } => {
                let again = row.is_some()
                    && self.focus == pane
                    && match pane {
                        Pane::Worktrees => row == self.selected_worktree_index(),
                        Pane::Findings => row == self.selected_finding_index(),
                        Pane::Details => false,
                    };
                self.focus_pane(pane);
                if let Some(i) = row {
                    self.select_index(pane, i);
                }
                if again {
                    self.focus = Pane::Details;
                }
            }
            Input::Scroll { pane, delta } => self.move_in(pane, delta),
            Input::Refresh => return self.request_scan(),
            Input::Help => self.help = true,
            Input::Filter => {
                self.editing_filter = true;
                self.focus = Pane::Findings;
            }
            Input::Severity => {
                self.severity = self.severity.next();
                self.finding_offset = 0;
                self.reconcile();
            }
            Input::Esc => {
                if !self.filter.is_empty() || self.severity != SeverityFilter::All {
                    self.filter.clear();
                    self.severity = SeverityFilter::All;
                    self.reconcile();
                } else if self.focus == Pane::Details {
                    return self.input(Input::Left);
                }
            }
            Input::Quit => return Effect::Quit,
            Input::Char(_) | Input::Backspace => {}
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
    let next = index
        .saturating_add(delta)
        .clamp(0, keys.len() as isize - 1) as usize;
    Some(keys[next].clone())
}

/// Smallest scroll change that keeps `selected` within `rows` visible rows.
fn follow(offset: usize, selected: usize, rows: usize) -> usize {
    if rows == 0 {
        return selected;
    }
    if selected < offset {
        selected
    } else if selected >= offset + rows {
        selected + 1 - rows
    } else {
        offset
    }
}
