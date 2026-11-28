//! Rendering only: reads `App`, never mutates it or performs I/O.

use std::sync::OnceLock;
use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table,
    TableState, Wrap,
};

use super::app::{App, Failure, Input, Pane, SeverityFilter, Subject, Viewport};
use super::labels;
use crate::model::{
    Code, Confidence, CoverageState, DiskState, Evidence, Finding, Resource, ResourceId,
    ResourceState, Severity, Val,
};
use crate::output::sanitize::line as clean;
use crate::output::text::evidence;
use crate::report::{Report, Status, WorktreeRow};

pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 16;
/// At this width the Details pane moves beside the lists.
const WIDE: u16 = 120;

// ---------------------------------------------------------------- styling

/// <https://no-color.org>: keep modifiers, drop colours.
fn no_color() -> bool {
    static NO_COLOR: OnceLock<bool> = OnceLock::new();
    *NO_COLOR.get_or_init(|| std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()))
}

fn fg(c: Color) -> Style {
    if no_color() {
        Style::new()
    } else {
        Style::new().fg(c)
    }
}

const ACCENT: Color = Color::Cyan;
const MUTED: Color = Color::DarkGray;

fn muted() -> Style {
    if no_color() {
        Style::new().add_modifier(Modifier::DIM)
    } else {
        fg(MUTED)
    }
}

fn sev_style(s: Severity) -> Style {
    match s {
        Severity::Error => fg(Color::Red).bold(),
        Severity::Warning => fg(Color::Yellow).bold(),
        Severity::Info => fg(Color::Blue),
    }
}

fn sev_glyph(s: Severity) -> &'static str {
    match s {
        Severity::Error => "✖",
        Severity::Warning => "▲",
        Severity::Info => "•",
    }
}

fn section(title: &str) -> Line<'static> {
    Line::from(Span::styled(title.to_uppercase(), fg(ACCENT).bold()))
}

fn pane_block(n: char, title: &str, extra: Vec<Span<'static>>, focused: bool) -> Block<'static> {
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            n.to_string(),
            if focused { fg(ACCENT).bold() } else { muted() },
        ),
        Span::raw(" "),
        Span::styled(
            title.to_owned(),
            if focused {
                Style::new().bold()
            } else {
                Style::new().fg(Color::Reset)
            },
        ),
    ];
    spans.extend(extra);
    spans.push(Span::raw(" "));
    let (border, kind) = match (focused, no_color()) {
        (true, true) => (Style::new(), BorderType::Double),
        (true, false) => (fg(ACCENT), BorderType::Rounded),
        (false, _) => (muted(), BorderType::Rounded),
    };
    Block::new()
        .borders(Borders::ALL)
        .border_type(kind)
        .border_style(border)
        .title(Line::from(spans))
}

fn highlight(focused: bool) -> Style {
    if focused {
        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::new().add_modifier(Modifier::BOLD)
    }
}

// ---------------------------------------------------------------- text helpers

/// Sanitise and shorten to `w` characters, cutting the end.
fn fit(s: &str, w: usize) -> String {
    let s = clean(s, 2000);
    if s.chars().count() <= w {
        return s;
    }
    if w == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(w - 1).collect();
    out.push('…');
    out
}

/// Sanitise and shorten to `w` characters, cutting the middle so both the
/// prefix and the distinguishing suffix stay visible.
fn fit_mid(s: &str, w: usize) -> String {
    let s = clean(s, 2000);
    let n = s.chars().count();
    if n <= w {
        return s;
    }
    if w < 5 {
        return fit(&s, w);
    }
    let tail = (w - 1) / 2;
    let head = w - 1 - tail;
    let mut out: String = s.chars().take(head).collect();
    out.push('…');
    out.extend(s.chars().skip(n - tail));
    out
}

fn home_relative(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s.into_owned(),
    }
}

/// Word-wrap `text` to `width` columns behind `lead` on the first line and
/// matching indentation on the rest, so wrapped text stays aligned.
fn hanging(lead: Span<'static>, text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    let indent = lead.width();
    let room = width.saturating_sub(indent).max(10);
    let mut rows: Vec<String> = vec![String::new()];
    let words = text.split(' ').flat_map(|w| {
        let chars: Vec<char> = w.chars().collect();
        chars
            .chunks(room)
            .map(|c| c.iter().collect::<String>())
            .collect::<Vec<_>>()
    });
    for word in words {
        let word = word.as_str();
        let cur = rows.last_mut().expect("one row");
        let need = cur.chars().count() + usize::from(!cur.is_empty()) + word.chars().count();
        if !cur.is_empty() && need > room {
            rows.push(String::new());
        }
        let cur = rows.last_mut().expect("one row");
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let first = if i == 0 {
                lead.clone()
            } else {
                Span::raw(" ".repeat(indent))
            };
            Line::from(vec![first, Span::styled(row, style)])
        })
        .collect()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ---------------------------------------------------------------- report queries

fn owned<'a>(r: &'a Report, id: &str) -> impl Iterator<Item = &'a Resource> {
    r.resources
        .iter()
        .filter(move |res| res.owner.as_ref().is_some_and(|o| o.0 == id))
}

fn resource<'a>(r: &'a Report, id: &ResourceId) -> Option<&'a Resource> {
    r.resources.iter().find(|res| &res.id == id)
}

fn findings_for<'a>(r: &'a Report, id: &str) -> Vec<&'a Finding> {
    r.findings
        .iter()
        .filter(|f| f.worktree_ids.iter().any(|w| w.0 == id))
        .collect()
}

/// Compose container resources carry "project (running|stopped)".
fn container_running(res: &Resource) -> bool {
    res.detail.ends_with("(running)")
}

struct Live {
    listeners: usize,
    containers: usize,
}

fn live(r: &Report, id: &str) -> Live {
    let mut l = Live {
        listeners: 0,
        containers: 0,
    };
    for res in owned(r, id) {
        match res.id {
            ResourceId::Listener { .. } => l.listeners += 1,
            ResourceId::Container(_) if container_running(res) => l.containers += 1,
            _ => {}
        }
    }
    l
}

fn is_stale(w: &WorktreeRow) -> bool {
    w.prunable || w.disk != DiskState::Present
}

fn worktree_glyph(w: &WorktreeRow) -> Span<'static> {
    if w.excluded.is_some() {
        Span::styled("⊘", muted())
    } else if let Some(s) = w.worst {
        Span::styled(sev_glyph(s), sev_style(s))
    } else if is_stale(w) {
        Span::styled("◌", fg(Color::Yellow))
    } else if w.active {
        Span::styled("●", fg(Color::Green))
    } else {
        Span::styled("○", muted())
    }
}

/// Last path component of an id, plus the rest as a dim prefix.
fn split_id(id: &str) -> (String, String) {
    let id = match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && id.starts_with(&h) => format!("~{}", &id[h.len()..]),
        _ => id.to_owned(),
    };
    match id.rfind('/') {
        Some(i) => (id[..=i].to_owned(), id[i + 1..].to_owned()),
        None => (String::new(), id),
    }
}

/// A worktree name in `w` columns: the full id when it fits, otherwise the
/// distinguishing last component with as much of its parent as fits.
fn worktree_name(id: &str, w: usize) -> Vec<Span<'static>> {
    let (parent, leaf) = split_id(id);
    let leaf = clean(&leaf, 400);
    let parent = clean(&parent, 400);
    let leaf_w = leaf.chars().count();
    if leaf_w >= w {
        return vec![Span::raw(fit_mid(&leaf, w))];
    }
    let room = w - leaf_w;
    let pc = parent.chars().count();
    let prefix = if pc <= room {
        parent
    } else if room >= 2 {
        let keep: String = parent.chars().skip(pc - (room - 1)).collect();
        format!("…{keep}")
    } else {
        String::new()
    };
    vec![Span::styled(prefix, muted()), Span::raw(leaf)]
}

fn short_resource(r: &ResourceId) -> String {
    match r {
        ResourceId::Port(p) => format!("port {p}"),
        ResourceId::Listener { addr, port } => format!("{addr}:{port}"),
        ResourceId::Database(t) => format!("db {}/{}", t.port, t.name),
        ResourceId::ComposeProject(p) => format!("compose {p}"),
        ResourceId::Container(c) => format!("container {c}"),
        ResourceId::Worktree(w) => split_id(&w.0).1,
        ResourceId::EnvFile { worktree, file } => format!("{}/{file}", split_id(&worktree.0).1),
        ResourceId::Collector(c) => format!("{c} probe"),
    }
}

/// What a finding is about, for list rows. An unverified value names its
/// key rather than the worktree, which the row already shows.
fn subject(f: &Finding) -> String {
    if f.code == Code::ConfigValueUnverified {
        let key = f.evidence.iter().find_map(|e| match e {
            Evidence::EnvValue { source, .. } => Some(source.to_string()),
            _ => None,
        });
        if let Some(k) = key {
            return k;
        }
        if let Some(Val::Text { text }) = &f.observed {
            return text.clone();
        }
    }
    f.resource.as_ref().map(short_resource).unwrap_or_default()
}

fn short_worktrees(f: &Finding) -> String {
    f.worktree_ids
        .iter()
        .map(|w| split_id(&w.0).1)
        .collect::<Vec<_>>()
        .join(", ")
}

fn repo_name(r: &Report) -> String {
    r.worktrees
        .iter()
        .find(|w| w.primary)
        .or(r.worktrees.first())
        .map(|w| split_id(&w.id.0).1)
        .unwrap_or_else(|| "repository".into())
}

// ---------------------------------------------------------------- layout

pub struct Areas {
    pub header: Rect,
    pub worktrees: Rect,
    pub findings: Rect,
    pub details: Rect,
    pub footer: Rect,
    pub too_small: bool,
}

pub fn layout(area: Rect, app: &App) -> Areas {
    let too_small = area.width < MIN_WIDTH || area.height < MIN_HEIGHT;
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    let rows = app.report.as_ref().map_or(1, |r| r.worktrees.len().max(1)) as u16;
    let (worktrees, findings, details) = if body.width >= WIDE {
        let left_w = (body.width * 11 / 20).max(64);
        let [left, right] =
            Layout::horizontal([Constraint::Length(left_w), Constraint::Min(0)]).areas(body);
        let wt_h = (rows + 3).min(left.height * 3 / 5).max(5);
        let [wt, fd] = Layout::vertical([Constraint::Length(wt_h), Constraint::Min(0)]).areas(left);
        (wt, fd, right)
    } else {
        let wt_h = (rows + 3).min(body.height * 2 / 5).max(5);
        let n = app.visible_findings().len().max(3) as u16;
        let fd_h = (n + 2).min(body.height.saturating_sub(wt_h) / 2).max(4);
        let [wt, fd, dt] = Layout::vertical([
            Constraint::Length(wt_h),
            Constraint::Length(fd_h),
            Constraint::Min(0),
        ])
        .areas(body);
        (wt, fd, dt)
    };
    Areas {
        header,
        worktrees,
        findings,
        details,
        footer,
        too_small,
    }
}

fn inner(r: Rect) -> Rect {
    r.inner(Margin::new(1, 1))
}

/// Details text area: inside the border with one column of padding.
fn details_text(r: Rect) -> Rect {
    inner(r).inner(Margin::new(1, 0))
}

/// Measure every pane for the current frame (see `App::sync_viewport`).
pub fn viewport(areas: &Areas, app: &App) -> Viewport {
    let text = details_text(areas.details);
    let content = Paragraph::new(detail_lines(app, text.width as usize))
        .wrap(Wrap { trim: false })
        .line_count(text.width);
    Viewport {
        worktrees: inner(areas.worktrees).height.saturating_sub(1) as usize,
        findings: inner(areas.findings).height as usize,
        details: text.height as usize,
        details_content: content,
    }
}

fn contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// Map a click to an input. Rows map through the list's scroll offset.
pub fn click(areas: &Areas, app: &App, x: u16, y: u16) -> Option<Input> {
    if areas.too_small {
        return None;
    }
    if contains(areas.footer, x, y) {
        let mut col = areas.footer.x;
        for (key, label, input) in hints(app) {
            let w = (key.chars().count() + label.chars().count() + 3) as u16;
            if x >= col && x < col + w {
                return Some(input);
            }
            col += w;
        }
        return None;
    }
    if app.help {
        return Some(Input::Esc);
    }
    let pane = pane_at(areas, x, y)?;
    let row = match pane {
        Pane::Worktrees => {
            let i = inner(areas.worktrees);
            (y > i.y && y < i.y + i.height)
                .then(|| app.worktree_offset + (y - i.y - 1) as usize)
                .filter(|&n| n < app.report.as_ref().map_or(0, |r| r.worktrees.len()))
        }
        Pane::Findings => {
            let i = inner(areas.findings);
            (y >= i.y && y < i.y + i.height)
                .then(|| app.finding_offset + (y - i.y) as usize)
                .filter(|&n| n < app.visible_findings().len())
        }
        Pane::Details => None,
    };
    Some(Input::Click { pane, row })
}

pub fn pane_at(areas: &Areas, x: u16, y: u16) -> Option<Pane> {
    [
        (areas.worktrees, Pane::Worktrees),
        (areas.findings, Pane::Findings),
        (areas.details, Pane::Details),
    ]
    .into_iter()
    .find(|(r, _)| contains(*r, x, y))
    .map(|(_, p)| p)
}

// ---------------------------------------------------------------- render

pub fn render(f: &mut Frame, app: &App, now: Instant) {
    let area = f.area();
    let areas = layout(area, app);
    if areas.too_small {
        f.render_widget(
            Paragraph::new(vec![
                Line::from("Terminal too small").bold(),
                Line::from(format!(
                    "{}×{} — Forvi needs at least {MIN_WIDTH}×{MIN_HEIGHT}",
                    area.width, area.height
                )),
                Line::from(Span::styled("q quits", muted())),
            ])
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
            Rect {
                y: area.y + area.height / 2 - 1.min(area.height / 2),
                height: 3.min(area.height),
                ..area
            },
        );
        return;
    }
    render_header(f, app, areas.header, now);
    render_footer(f, app, areas.footer);

    let Some(report) = &app.report else {
        let body = Rect {
            y: areas.header.y + areas.header.height,
            height: area
                .height
                .saturating_sub(areas.header.height + areas.footer.height),
            ..area
        };
        let (title, lines) = match &app.error {
            Some(e) => failure_lines(e),
            None => (
                "Forvi",
                vec![
                    Line::from(vec![
                        Span::styled(spinner(app, now), fg(ACCENT)),
                        Span::raw(" Scanning worktrees, listeners, env files and containers…"),
                    ]),
                    Line::from(Span::styled(
                        "Forvi only reads: it never changes files, processes or containers.",
                        muted(),
                    )),
                ],
            ),
        };
        let pad = body.height.saturating_sub(lines.len() as u16 + 2) / 2;
        f.render_widget(
            Paragraph::new(lines)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .block(
                    Block::new()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(muted())
                        .title(format!(" {title} "))
                        .padding(ratatui::widgets::Padding::top(pad)),
                ),
            body,
        );
        return;
    };

    render_worktrees(f, app, report, areas.worktrees);
    render_findings(f, app, report, areas.findings);
    render_details(f, app, areas.details);
    if app.help {
        render_help(f, area);
    }
}

fn failure_lines(e: &Failure) -> (&'static str, Vec<Line<'static>>) {
    let message: Vec<Line> = e
        .message
        .lines()
        .map(|l| Line::from(clean(l, 2000)))
        .collect();
    match e.kind {
        "config_not_found" => (
            "Set up Forvi",
            vec![
                Line::from(Span::styled(
                    "This repository has no .forvi.toml yet",
                    fg(ACCENT).bold(),
                )),
                Line::from(""),
                Line::from(
                    "Forvi checks that every worktree has its own ports, database and Compose project.",
                ),
                Line::from(
                    "It reads which env keys hold them from one file in the primary worktree.",
                ),
                Line::from(""),
                Line::from(vec![
                    Span::styled("1 ", fg(ACCENT).bold()),
                    Span::raw("run "),
                    Span::styled("forvi init", Style::new().bold()),
                    Span::raw(" in the primary worktree (another terminal is fine)"),
                ]),
                Line::from(vec![
                    Span::styled("2 ", fg(ACCENT).bold()),
                    Span::raw("uncomment the [[ports]], [database] and [compose] entries you use"),
                ]),
                Line::from(vec![
                    Span::styled("3 ", fg(ACCENT).bold()),
                    Span::raw("this dashboard picks the file up within 5 s"),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    clean(e.message.lines().next().unwrap_or(""), 2000),
                    muted(),
                )),
            ],
        ),
        "config_invalid" | "config_unreadable" => {
            let mut v = vec![
                Line::from(Span::styled(
                    ".forvi.toml has problems",
                    fg(Color::Yellow).bold(),
                )),
                Line::from(""),
            ];
            v.extend(message);
            v.push(Line::from(""));
            v.push(Line::from(Span::styled(
                "Fix the file; Forvi rescans every 5 s.",
                muted(),
            )));
            ("Configuration", v)
        }
        _ => {
            let mut v: Vec<Line> = message
                .into_iter()
                .map(|l| l.style(fg(Color::Red)))
                .collect();
            v.push(Line::from(""));
            v.push(Line::from(Span::styled("r retries · q quits", muted())));
            ("Scan failed", v)
        }
    }
}

fn spinner(app: &App, now: Instant) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let ms = now.duration_since(app.born).as_millis() / 100;
    FRAMES[(ms % FRAMES.len() as u128) as usize]
}

fn render_header(f: &mut Frame, app: &App, area: Rect, now: Instant) {
    let [top, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let brand = if no_color() {
        Span::styled(" forvi ", Style::new().reversed().bold())
    } else {
        Span::styled(" forvi ", Style::new().bg(ACCENT).fg(Color::Black).bold())
    };
    let mut left = vec![brand, Span::raw(" ")];
    let mut right: Vec<Span> = Vec::new();
    if app.blocked {
        right.push(Span::styled("collector blocked ", fg(Color::Yellow)));
    } else if app.scanning {
        right.push(Span::styled(spinner(app, now), fg(ACCENT)));
        right.push(Span::styled(
            if app.report.is_some() {
                " refreshing "
            } else {
                " scanning "
            },
            muted(),
        ));
    } else if let Some(t) = app.last_completed {
        right.push(Span::styled(
            format!("↻ {}s ago ", now.duration_since(t).as_secs()),
            muted(),
        ));
    }
    if app.error.is_some() && app.report.is_some() {
        right.insert(0, Span::styled("last refresh failed · ", fg(Color::Red)));
    }

    if let Some(r) = &app.report {
        let s = &r.summary;
        left.push(Span::styled(fit(&repo_name(r), 32), Style::new().bold()));
        left.push(Span::styled(
            format!("  {}   ", plural(s.worktrees, "worktree", "worktrees")),
            muted(),
        ));
        if s.errors > 0 {
            left.push(Span::styled(
                format!("✖ {}  ", plural(s.errors, "error", "errors")),
                sev_style(Severity::Error),
            ));
        }
        if s.warnings > 0 {
            left.push(Span::styled(
                format!("▲ {}  ", plural(s.warnings, "warning", "warnings")),
                sev_style(Severity::Warning),
            ));
        }
        if s.unverified > 0 {
            left.push(Span::styled(
                format!("? {} unverified  ", s.unverified),
                fg(Color::Magenta),
            ));
        }
        let verdict = match r.status {
            Status::Incomplete => Span::styled("◐ incomplete scan", fg(Color::Yellow).bold()),
            Status::Error => Span::styled("✖ scan error", sev_style(Severity::Error)),
            _ if !r.checks.any() => {
                Span::styled("! nothing configured to verify", fg(Color::Yellow).bold())
            }
            _ if s.errors == 0 && s.warnings == 0 => {
                Span::styled("✓ isolated", fg(Color::Green).bold())
            }
            _ => Span::raw(""),
        };
        left.push(verdict);
        f.render_widget(Paragraph::new(coverage_line(r)), bottom);
    }
    let rw: u16 = right.iter().map(|s| s.width() as u16).sum();
    let [l, rr] = Layout::horizontal([Constraint::Min(0), Constraint::Length(rw)]).areas(top);
    f.render_widget(Paragraph::new(Line::from(left)), l);
    f.render_widget(Paragraph::new(Line::from(right)), rr);
}

fn coverage_line(r: &Report) -> Line<'static> {
    let mut spans = vec![Span::styled(" checks ", muted())];
    if r.checks.any() {
        let mut parts = Vec::new();
        if !r.checks.ports.is_empty() {
            parts.push(format!("ports {}", fit(&r.checks.ports.join(","), 30)));
        }
        if r.checks.database {
            parts.push("database".into());
        }
        if r.checks.compose {
            parts.push("compose".into());
        }
        spans.push(Span::raw(parts.join(" · ")));
    } else {
        spans.push(Span::styled(
            "none — declare ports, database or compose in .forvi.toml",
            fg(Color::Yellow),
        ));
    }
    spans.push(Span::styled("   probes ", muted()));
    for (name, c) in r.coverage.all() {
        let label = if name == "ports" { "sockets" } else { name };
        let (glyph, style) = match c.state {
            CoverageState::Complete => ("✓", fg(Color::Green)),
            CoverageState::Partial => ("◐", fg(Color::Yellow)),
            CoverageState::Unavailable if c.required => ("✗", fg(Color::Red)),
            CoverageState::Unavailable => ("✗", muted()),
            CoverageState::NotApplicable => ("–", muted()),
        };
        spans.push(Span::raw(format!("{label} ")));
        spans.push(Span::styled(format!("{glyph}  "), style));
    }
    Line::from(spans)
}

fn render_worktrees(f: &mut Frame, app: &App, r: &Report, area: Rect) {
    let focused = app.focus == Pane::Worktrees;
    let width = inner(area).width as usize;
    // marker(2) + glyph(2) + name + branch + live(12) + spacing
    let live_w = 12usize;
    let flex = width.saturating_sub(2 + 2 + live_w + 2);
    let (name_w, branch_w) = if flex < 30 {
        (flex, 0)
    } else {
        let n = (flex * 11 / 20).max(14);
        (n, flex - n - 1)
    };
    let rows: Vec<Row> = r
        .worktrees
        .iter()
        .map(|w| {
            let mut name = worktree_name(
                &w.id.0,
                name_w.saturating_sub(if w.primary { 2 } else { 0 }),
            );
            if w.primary {
                name.push(Span::styled(" ★", fg(Color::Yellow)));
            }
            let branch = match (&w.branch, &w.head) {
                (Some(b), _) => Span::raw(fit_mid(b, branch_w)),
                (None, Some(h)) => Span::styled(
                    fit(&format!("detached {}", &h[..h.len().min(7)]), branch_w),
                    muted(),
                ),
                (None, None) => Span::styled("detached", muted()),
            };
            let l = live(r, &w.id.0);
            let live = if is_stale(w) {
                Span::styled("missing", fg(Color::Yellow))
            } else if w.excluded.is_some() {
                Span::styled("excluded", muted())
            } else if l.listeners + l.containers == 0 {
                Span::styled("idle", muted())
            } else {
                let mut parts = Vec::new();
                if l.listeners > 0 {
                    parts.push(format!("{}⇅", l.listeners));
                }
                if l.containers > 0 {
                    parts.push(format!("{}▣", l.containers));
                }
                Span::styled(parts.join(" "), fg(Color::Green))
            };
            Row::new(vec![
                Cell::from(worktree_glyph(w)),
                Cell::from(Line::from(name)),
                Cell::from(branch),
                Cell::from(live),
            ])
        })
        .collect();
    let header = Row::new(vec!["", "WORKTREE", "BRANCH", "RUNNING"]).style(muted());
    let mut state = TableState::default()
        .with_offset(app.worktree_offset)
        .with_selected(app.selected_worktree_index());
    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Length(name_w as u16),
            Constraint::Length(branch_w as u16),
            Constraint::Length(live_w as u16),
        ],
    )
    .header(header)
    .column_spacing(1)
    .highlight_symbol(Text::from(if focused { "▌" } else { "▏" }))
    .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
    .row_highlight_style(highlight(focused))
    .block(pane_block(
        '1',
        "Worktrees",
        vec![Span::styled(format!(" {}", r.worktrees.len()), muted())],
        focused,
    ));
    f.render_stateful_widget(table, area, &mut state);
}

fn render_findings(f: &mut Frame, app: &App, r: &Report, area: Rect) {
    let focused = app.focus == Pane::Findings;
    let visible = app.visible_findings();
    let s = &r.summary;
    let mut extra = Vec::new();
    for (n, sev) in [
        (s.errors, Severity::Error),
        (s.warnings, Severity::Warning),
        (s.infos, Severity::Info),
    ] {
        if n > 0 {
            extra.push(Span::raw(" "));
            extra.push(Span::styled(
                format!("{}{n}", sev_glyph(sev)),
                sev_style(sev),
            ));
        }
    }
    if app.severity != SeverityFilter::All {
        extra.push(Span::styled(
            format!(" · showing {}", app.severity.label()),
            fg(ACCENT),
        ));
    }
    if !app.filter.is_empty() || app.editing_filter {
        extra.push(Span::styled(" · /", fg(ACCENT)));
        extra.push(Span::raw(fit(&app.filter, 24)));
        if app.editing_filter {
            extra.push(Span::styled("▏", fg(ACCENT)));
        }
    }
    let block = pane_block('2', "Findings", extra, focused);

    if visible.is_empty() {
        let lines = empty_findings(app, r);
        let ih = inner(area).height;
        let pad = ih.saturating_sub(lines.len() as u16) / 2;
        f.render_widget(
            Paragraph::new(lines)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .block(block.padding(ratatui::widgets::Padding::top(pad))),
            area,
        );
        return;
    }

    let width = inner(area).width as usize;
    let title_w = 32usize.min(width.saturating_sub(6) * 3 / 5);
    let rest = width.saturating_sub(2 + 2 + title_w + 1);
    let items: Vec<ListItem> = visible
        .iter()
        .map(|fd| {
            let info = fd.severity == Severity::Info;
            let subject = subject(fd);
            let who = short_worktrees(fd);
            let mut spans = vec![
                Span::styled(sev_glyph(fd.severity), sev_style(fd.severity)),
                Span::raw(" "),
                Span::styled(
                    format!("{:<title_w$}", fit(labels::title(fd.code), title_w)),
                    if info { muted() } else { Style::new() },
                ),
                Span::raw(" "),
            ];
            let subject = fit(&subject, rest);
            let left = rest.saturating_sub(subject.chars().count() + 2);
            spans.push(Span::raw(subject));
            if !who.is_empty() && left > 3 {
                spans.push(Span::styled(format!("  {}", fit(&who, left)), muted()));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let mut state = ListState::default()
        .with_offset(app.finding_offset)
        .with_selected(app.selected_finding_index());
    let list = List::new(items)
        .highlight_symbol(Line::from(if focused { "▌ " } else { "▏ " }))
        .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
        .highlight_style(highlight(focused))
        .block(block);
    f.render_stateful_widget(list, area, &mut state);
}

fn empty_findings(app: &App, r: &Report) -> Vec<Line<'static>> {
    if !app.filter.is_empty() || app.severity != SeverityFilter::All {
        return vec![
            Line::from("No findings match the filter").bold(),
            Line::from(Span::styled(
                format!("{} hidden · Esc clears the filter", r.findings.len()),
                muted(),
            )),
        ];
    }
    if !r.checks.any() {
        return vec![
            Line::from(Span::styled(
                "Nothing to verify yet",
                fg(Color::Yellow).bold(),
            )),
            Line::from(""),
            Line::from("No findings does not mean isolated: .forvi.toml declares"),
            Line::from("no ports, database or Compose project to check."),
            Line::from(""),
            Line::from(Span::styled(
                "Uncomment them in the primary worktree's .forvi.toml, then press r.",
                muted(),
            )),
            Line::from(Span::styled(
                "Running servers and containers are still listed per worktree.",
                muted(),
            )),
        ];
    }
    let mut what = Vec::new();
    if !r.checks.ports.is_empty() {
        what.push("ports");
    }
    if r.checks.database {
        what.push("databases");
    }
    if r.checks.compose {
        what.push("Compose projects");
    }
    vec![
        Line::from(Span::styled(
            "✓ No isolation problems",
            fg(Color::Green).bold(),
        )),
        Line::from(""),
        Line::from(format!(
            "{} checked for shared {}.",
            plural(r.worktrees.len(), "worktree", "worktrees"),
            what.join(", ")
        )),
        Line::from(Span::styled(
            "Rescanned every 5 s · r refreshes now",
            muted(),
        )),
    ]
}

fn render_details(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.focus == Pane::Details;
    let title = match (app.subject, app.selected(), app.selected_worktree_row()) {
        (Subject::Finding, Some(fd), _) => fit(fd.code.as_str(), 40),
        (_, _, Some(w)) => fit(&split_id(&w.id.0).1, 40),
        _ => String::new(),
    };
    let text = details_text(area);
    let lines = detail_lines(app, text.width as usize);
    let total = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .line_count(text.width);
    let mut extra = vec![Span::styled(format!(" · {title}"), muted())];
    if total > text.height as usize {
        let end = (app.detail_scroll + text.height as usize).min(total);
        extra.push(Span::styled(
            format!(" {}–{}/{}", app.detail_scroll + 1, end, total),
            muted(),
        ));
    }
    f.render_widget(pane_block('3', "Details", extra, focused), area);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0)),
        text,
    );
}

pub fn detail_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let Some(r) = &app.report else {
        return Vec::new();
    };
    match (app.subject, app.selected()) {
        (Subject::Finding, Some(fd)) => finding_detail(fd, width),
        _ => match app.selected_worktree_row() {
            Some(w) => worktree_detail(r, w, width),
            None => vec![Line::from(Span::styled("No worktree selected.", muted()))],
        },
    }
}

fn kv(key: &str, value: Vec<Span<'static>>) -> Line<'static> {
    let mut spans = vec![Span::styled(format!("{key:<10}"), muted())];
    spans.extend(value);
    Line::from(spans)
}

fn state_span(state: ResourceState, ports_probe_ok: bool) -> Span<'static> {
    match state {
        ResourceState::Owned => Span::styled("✓ listening", fg(Color::Green)),
        ResourceState::Idle if ports_probe_ok => Span::styled("○ not running", muted()),
        ResourceState::Idle => Span::styled(
            "? not verified (socket probe incomplete)",
            fg(Color::Magenta),
        ),
        ResourceState::Conflicting => Span::styled("✖ conflict", sev_style(Severity::Error)),
        ResourceState::Unknown => {
            Span::styled("▲ held by an unknown process", sev_style(Severity::Warning))
        }
        ResourceState::Shared => Span::styled("⇄ declared shared", fg(ACCENT)),
        ResourceState::Orphaned => Span::styled("▲ leftover", sev_style(Severity::Warning)),
        ResourceState::Unverified => Span::styled("? unverified", fg(Color::Magenta)),
    }
}

fn worktree_detail(r: &Report, w: &WorktreeRow, width: usize) -> Vec<Line<'static>> {
    let id = &w.id.0;
    let issues = findings_for(r, id);
    let mut out = vec![Line::from(vec![
        worktree_glyph(w),
        Span::raw(" "),
        Span::styled(clean(id, 400), Style::new().bold()),
        if w.primary {
            Span::styled("  ★ primary", fg(Color::Yellow))
        } else {
            Span::raw("")
        },
    ])];
    let mut branch = vec![Span::styled(
        clean(w.branch.as_deref().unwrap_or("(detached HEAD)"), 400),
        fg(ACCENT),
    )];
    if let Some(h) = &w.head {
        branch.push(Span::styled(format!("  @ {}", clean(h, 40)), muted()));
    }
    if w.locked {
        branch.push(Span::styled("  locked", fg(Color::Yellow)));
    }
    out.push(kv("Branch", branch));
    out.extend(hanging(
        Span::styled(format!("{:<10}", "Path"), muted()),
        &clean(&home_relative(&w.path), 1000),
        Style::new(),
        width,
    ));
    let errors = issues
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = issues
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .count();
    let status = if let Some(reason) = &w.excluded {
        vec![Span::styled(
            format!("⊘ excluded from expectations ({})", clean(reason, 200)),
            muted(),
        )]
    } else if is_stale(w) {
        vec![Span::styled(
            "◌ directory missing or prunable — Git still lists it",
            fg(Color::Yellow),
        )]
    } else if errors + warnings > 0 {
        let mut v = Vec::new();
        if errors > 0 {
            v.push(Span::styled(
                format!("✖ {}", plural(errors, "error", "errors")),
                sev_style(Severity::Error),
            ));
        }
        if warnings > 0 {
            if !v.is_empty() {
                v.push(Span::raw("  "));
            }
            v.push(Span::styled(
                format!("▲ {}", plural(warnings, "warning", "warnings")),
                sev_style(Severity::Warning),
            ));
        }
        v
    } else if !r.checks.any() {
        vec![Span::styled(
            "not verified — no checks configured",
            fg(Color::Yellow),
        )]
    } else if w.active {
        vec![Span::styled(
            "● running, no conflicts found",
            fg(Color::Green),
        )]
    } else {
        vec![Span::styled(
            "○ idle, no conflicts in its configuration",
            muted(),
        )]
    };
    out.push(kv("Status", status));

    let ports_ok = r.coverage.ports.state == CoverageState::Complete;

    // Declared ports.
    out.push(Line::from(""));
    out.push(section("Ports"));
    if r.checks.ports.is_empty() {
        out.push(Line::from(Span::styled(
            "  not checked — no [[ports]] in .forvi.toml",
            muted(),
        )));
    } else {
        for name in &r.checks.ports {
            let mut spans = vec![Span::raw(format!("  {:<8} ", fit(name, 8)))];
            match w.ports.iter().find(|p| &p.name == name) {
                Some(p) => {
                    spans.push(Span::styled(format!("{:<6}", p.port), Style::new().bold()));
                    spans.push(Span::styled(format!("{:<5}", p.source), muted()));
                    let why = issues.iter().find(|f| {
                        matches!(&f.resource, Some(ResourceId::Port(n)) if *n == p.port)
                            || matches!(&f.resource, Some(ResourceId::Listener { port, .. }) if *port == p.port)
                    });
                    match (why, resource(r, &ResourceId::Port(p.port))) {
                        (Some(f), _) if f.severity > Severity::Info => spans.push(Span::styled(
                            format!(
                                "{} {}",
                                sev_glyph(f.severity),
                                labels::title(f.code).to_lowercase()
                            ),
                            sev_style(f.severity),
                        )),
                        (_, Some(res)) => spans.push(state_span(res.state, ports_ok)),
                        _ => {}
                    }
                }
                None if w.excluded.is_some() || is_stale(w) => {
                    spans.push(Span::styled("—", muted()))
                }
                None => spans.push(Span::styled(
                    "— not resolved (see issues below)",
                    fg(Color::Magenta),
                )),
            }
            out.push(Line::from(spans));
        }
    }

    // Everything listening from this worktree, declared or not.
    out.push(Line::from(""));
    out.push(section("Listening"));
    let listeners: Vec<&Resource> = owned(r, id)
        .filter(|res| matches!(res.id, ResourceId::Listener { .. }))
        .collect();
    if listeners.is_empty() {
        out.push(Line::from(Span::styled(
            if ports_ok {
                "  nothing is listening from this worktree"
            } else {
                "  ? socket probe incomplete — listeners may be missing"
            },
            muted(),
        )));
    }
    let inferred = listeners
        .iter()
        .any(|res| res.confidence != Confidence::Confirmed);
    let detail_w = width.saturating_sub(2 + 22 + 12).max(8);
    for res in listeners {
        let ResourceId::Listener { addr, port } = &res.id else {
            continue;
        };
        out.push(Line::from(vec![
            Span::raw(format!("  {:<22}", fit(&format!("{addr}:{port}"), 21))),
            Span::raw(format!("{:<detail_w$}", fit(&res.detail, detail_w - 1))),
            match res.confidence {
                Confidence::Confirmed => Span::styled("✓ verified", fg(Color::Green)),
                _ => Span::styled("~ inferred", fg(Color::Yellow)),
            },
        ]));
    }
    if inferred {
        out.extend(hanging(
            Span::styled("  ~ ", muted()),
            "inferred from the process's working directory; the holder was not confirmed",
            muted(),
            width,
        ));
    }

    // Database.
    out.push(Line::from(""));
    out.push(section("Database"));
    match (&w.database, r.checks.database) {
        (_, false) => out.push(Line::from(Span::styled(
            "  not checked — no [database] in .forvi.toml",
            muted(),
        ))),
        (Some(db), true) => {
            let res = r
                .resources
                .iter()
                .find(|res| matches!(&res.id, ResourceId::Database(t) if &t.to_string() == db));
            let state = match res.map(|x| x.state) {
                Some(ResourceState::Conflicting) => {
                    Span::styled("✖ not isolated", sev_style(Severity::Error))
                }
                Some(ResourceState::Shared) => Span::styled("⇄ declared shared", fg(ACCENT)),
                _ => Span::styled("✓ isolated", fg(Color::Green)),
            };
            out.push(Line::from(vec![
                Span::raw(format!("  {}  ", clean(db, 200))),
                state,
            ]));
            out.push(Line::from(Span::styled(
                "  compared across worktrees' env files; never connected to",
                muted(),
            )));
        }
        (None, true) => out.push(Line::from(Span::styled(
            if w.excluded.is_some() || is_stale(w) {
                "  —"
            } else {
                "  — not resolved (see issues below)"
            },
            fg(Color::Magenta),
        ))),
    }

    // Compose and containers.
    out.push(Line::from(""));
    out.push(section("Compose"));
    if r.checks.compose {
        match &w.compose_project {
            Some(p) => {
                let state = resource(r, &ResourceId::ComposeProject(p.clone())).map(|x| x.state);
                out.push(Line::from(vec![
                    Span::raw(format!("  project {}  ", clean(p, 200))),
                    match state {
                        Some(ResourceState::Conflicting) => {
                            Span::styled("✖ conflict", sev_style(Severity::Error))
                        }
                        Some(ResourceState::Shared) => {
                            Span::styled("⇄ declared shared", fg(ACCENT))
                        }
                        _ => Span::styled("✓ unique", fg(Color::Green)),
                    },
                ]));
            }
            None => out.push(Line::from(Span::styled(
                "  — no project resolved",
                fg(Color::Magenta),
            ))),
        }
    } else {
        out.push(Line::from(Span::styled(
            "  not checked — no [compose] in .forvi.toml",
            muted(),
        )));
    }
    let containers: Vec<&Resource> = owned(r, id)
        .filter(|res| matches!(res.id, ResourceId::Container(_)))
        .collect();
    if r.coverage.docker.state != CoverageState::Complete {
        out.push(Line::from(Span::styled(
            format!(
                "  ? Docker not fully inspected: {}",
                clean(&r.coverage.docker.notes.join("; "), 200)
            ),
            fg(Color::Magenta),
        )));
    } else if containers.is_empty() {
        out.push(Line::from(Span::styled("  no containers", muted())));
    }
    for res in containers {
        let ResourceId::Container(name) = &res.id else {
            continue;
        };
        let running = container_running(res);
        out.push(Line::from(vec![
            Span::styled(
                if running { "  ● " } else { "  ○ " },
                if running { fg(Color::Green) } else { muted() },
            ),
            Span::raw(fit(name, 40)),
            Span::styled(
                format!("  {}", if running { "running" } else { "stopped" }),
                muted(),
            ),
            match res.state {
                ResourceState::Conflicting => {
                    Span::styled("  ✖ project conflict", sev_style(Severity::Error))
                }
                ResourceState::Shared => Span::styled("  ⇄ shared", fg(ACCENT)),
                _ => Span::raw(""),
            },
        ]));
    }

    // Problems naming this worktree.
    out.push(Line::from(""));
    out.push(section(&format!("Issues ({})", issues.len())));
    if issues.is_empty() {
        out.push(Line::from(Span::styled("  none", muted())));
    }
    for fd in issues {
        out.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(sev_glyph(fd.severity), sev_style(fd.severity)),
            Span::raw(format!(" {}", labels::title(fd.code))),
            Span::styled(
                {
                    let room = width.saturating_sub(6 + labels::title(fd.code).chars().count());
                    format!("  {}", fit(&subject(fd), room.max(4)))
                },
                muted(),
            ),
        ]));
        if fd.code == Code::ConfigValueUnverified {
            out.extend(hanging(
                Span::raw("    "),
                &clean(&fd.suggestion, 300),
                muted(),
                width,
            ));
        }
    }
    out
}

fn finding_detail(fd: &Finding, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![
        Line::from(vec![
            Span::styled(
                format!("{} {}", sev_glyph(fd.severity), fd.severity.label()),
                sev_style(fd.severity),
            ),
            Span::raw("  "),
            Span::styled(labels::title(fd.code), Style::new().bold()),
        ]),
        Line::from(vec![
            Span::styled(fd.code.as_str(), fg(ACCENT)),
            Span::styled("  ·  ", muted()),
            match fd.confidence {
                Confidence::Confirmed => Span::styled("confirmed", fg(Color::Green)),
                Confidence::Inferred => Span::styled("inferred", fg(Color::Yellow)),
                Confidence::Unknown => Span::styled("unverified", fg(Color::Magenta)),
            },
        ]),
    ];
    out.extend(hanging(
        Span::raw(""),
        labels::meaning(fd.code),
        muted().italic(),
        width,
    ));
    out.push(Line::from(""));
    if let Some(res) = &fd.resource {
        out.push(kv(
            "Resource",
            vec![Span::raw(clean(&res.to_string(), 400))],
        ));
    }
    if !fd.worktree_ids.is_empty() {
        out.push(kv(
            "Worktrees",
            vec![Span::raw(clean(
                &fd.worktree_ids
                    .iter()
                    .map(|w| w.0.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                1000,
            ))],
        ));
    }
    if let Some(e) = &fd.expected {
        out.push(kv("Expected", vec![Span::raw(clean(&e.to_string(), 400))]));
    }
    if let Some(o) = &fd.observed {
        out.push(kv(
            "Observed",
            vec![Span::styled(
                clean(&o.to_string(), 400),
                sev_style(fd.severity),
            )],
        ));
    }
    if !fd.evidence.is_empty() {
        out.push(Line::from(""));
        out.push(section("Evidence"));
        for ev in &fd.evidence {
            out.extend(hanging(
                Span::styled("  • ", muted()),
                &clean(&evidence(ev), 1000),
                Style::new(),
                width,
            ));
        }
    }
    out.push(Line::from(""));
    out.push(section("What to do"));
    out.extend(hanging(
        Span::styled("  → ", fg(ACCENT)),
        &clean(&fd.suggestion, 1000),
        Style::new(),
        width,
    ));
    out
}

// ---------------------------------------------------------------- footer & help

/// Key hints for the footer, each clickable.
fn hints(app: &App) -> Vec<(&'static str, &'static str, Input)> {
    if app.editing_filter {
        return vec![
            ("type", "to filter findings", Input::Char(' ')),
            ("⏎", "keep", Input::Enter),
            ("esc", "clear", Input::Esc),
        ];
    }
    if app.help {
        return vec![
            ("esc", "close help", Input::Esc),
            ("q", "quit", Input::Quit),
        ];
    }
    if app.report.is_none() {
        return vec![("r", "rescan", Input::Refresh), ("q", "quit", Input::Quit)];
    }
    let mut v = vec![
        (
            "↑↓",
            if app.focus == Pane::Details {
                "scroll"
            } else {
                "move"
            },
            Input::Down,
        ),
        ("⇥", "pane", Input::NextPane),
    ];
    if app.focus == Pane::Details {
        v.push(("←", "back", Input::Left));
    } else {
        v.push(("⏎", "inspect", Input::Enter));
    }
    v.extend([
        ("/", "filter", Input::Filter),
        ("s", "severity", Input::Severity),
        ("r", "refresh", Input::Refresh),
        ("?", "help", Input::Help),
        ("q", "quit", Input::Quit),
    ]);
    v
}

fn render_footer(f: &mut Frame, app: &App, area: Rect) {
    let mut spans = Vec::new();
    for (key, label, _) in hints(app) {
        spans.push(Span::styled(format!(" {key}"), fg(ACCENT).bold()));
        spans.push(Span::styled(format!(" {label} "), muted()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_help(f: &mut Frame, area: Rect) {
    let key = |k: &str, what: &str| {
        Line::from(vec![
            Span::styled(format!("{k:<18}"), fg(ACCENT).bold()),
            Span::raw(what.to_owned()),
        ])
    };
    let glyph = |g: &'static str, style: Style, what: &str| {
        Line::from(vec![
            Span::styled(format!("{g:<4}"), style),
            Span::raw(what.to_owned()),
        ])
    };
    let text = vec![
        section("Navigate"),
        key("↑↓  k j", "move selection, or scroll Details"),
        key("PgUp PgDn  ^u ^d", "move a page"),
        key("g  G  Home End", "first / last"),
        key("Tab  Shift-Tab", "next / previous pane"),
        key("1 2 3", "jump to Worktrees, Findings, Details"),
        key("⏎  → l", "inspect the selection in Details"),
        key("←  h  Esc", "back from Details"),
        key(
            "mouse",
            "click selects, click again inspects, wheel scrolls",
        ),
        Line::from(""),
        section("Findings"),
        key("/", "filter by code, title, worktree or resource"),
        key("s", "cycle severity: all → warnings+ → errors"),
        key("Esc", "clear filters"),
        key("r", "rescan now (also automatic every 5 s)"),
        Line::from(""),
        section("Worktree states"),
        glyph(
            "●",
            fg(Color::Green),
            "running something, no problems found",
        ),
        glyph(
            "○",
            muted(),
            "nothing running, configuration has no conflicts",
        ),
        glyph("✖ ▲", sev_style(Severity::Error), "has errors / warnings"),
        glyph(
            "◌",
            fg(Color::Yellow),
            "stale: directory missing or prunable",
        ),
        glyph("⊘", muted(), "excluded from expectations"),
        glyph(
            "★",
            fg(Color::Yellow),
            "primary worktree (holds .forvi.toml)",
        ),
        Line::from(""),
        section("Running column"),
        Line::from("N⇅  listening sockets started from the worktree"),
        Line::from("N▣  running containers of its Compose stacks"),
        Line::from(""),
        Line::from(Span::styled(
            "Hold ⌥ Option (Terminal, iTerm2) or Shift to select text with the mouse.",
            muted(),
        )),
    ];
    let w = area.width.saturating_sub(4).min(78);
    let h = area.height.saturating_sub(2).min(text.len() as u16 + 4);
    let popup = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(
            Block::new()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(fg(ACCENT))
                .padding(ratatui::widgets::Padding::new(2, 2, 1, 1))
                .title(Line::from(vec![Span::styled(
                    " Help ",
                    Style::new().bold(),
                )])),
        ),
        popup,
    );
}
