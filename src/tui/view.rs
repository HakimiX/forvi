//! Rendering only: reads `App`, never mutates it or performs I/O.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap,
};

use super::app::{App, Pane};
use crate::model::Severity;
use crate::output::sanitize::line;
use crate::output::text::evidence;
use crate::report::Status;

fn sev_style(s: Severity) -> Style {
    match s {
        Severity::Error => Style::new().red().bold(),
        Severity::Warning => Style::new().yellow().bold(),
        Severity::Info => Style::new().cyan(),
    }
}

pub fn render(f: &mut Frame, app: &App, now: Instant) {
    let area = f.area();
    let rows = app.report.as_ref().map_or(1, |r| r.worktrees.len().max(1)) as u16;
    let [header, table, findings, detail, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length((rows + 3).min(area.height / 3).max(4)),
        Constraint::Min(4),
        Constraint::Length(7),
        Constraint::Length(1),
    ])
    .areas(area);

    f.render_widget(Paragraph::new(header_line(app, now)), header);

    let Some(report) = &app.report else {
        let msg = app
            .error
            .as_deref()
            .map(|e| line(e, 2000))
            .unwrap_or_else(|| "Scanning worktrees, ports, env files and containers…".into());
        f.render_widget(
            Paragraph::new(msg)
                .wrap(Wrap { trim: false })
                .block(Block::new().borders(Borders::ALL).title(" Forvi ")),
            Rect {
                height: area.height.saturating_sub(1),
                ..area
            },
        );
        f.render_widget(Paragraph::new(footer_line()), footer);
        return;
    };

    // Worktrees.
    let wt_rows = report.worktrees.iter().map(|w| {
        let ports = w
            .ports
            .iter()
            .map(|p| p.port.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let state = if w.excluded.is_some() {
            Span::raw("EXCLUDED")
        } else if w.prunable || w.disk != crate::model::DiskState::Present {
            Span::raw("STALE")
        } else {
            match w.worst {
                Some(s) => Span::styled(
                    if s == Severity::Error {
                        "ERROR"
                    } else {
                        "WARN"
                    },
                    sev_style(s),
                ),
                None => Span::raw(if w.active { "OK" } else { "IDLE" }),
            }
        };
        Row::new(vec![
            Span::raw(line(&w.id.0, 30)),
            Span::raw(line(w.branch.as_deref().unwrap_or("(detached)"), 24)),
            Span::raw(ports),
            Span::raw(line(w.database.as_deref().map_or("-", short_db), 28)),
            Span::raw(line(w.compose_project.as_deref().unwrap_or("-"), 20)),
            state,
        ])
    });
    let mut wt_state = TableState::default();
    wt_state.select(
        app.selected_worktree
            .as_ref()
            .and_then(|id| report.worktrees.iter().position(|w| &w.id.0 == id)),
    );
    let focus_style = |p: Pane| {
        if app.focus == p {
            Style::new().bold()
        } else {
            Style::new()
        }
    };
    let t = Table::new(
        wt_rows,
        [
            Constraint::Percentage(22),
            Constraint::Percentage(18),
            Constraint::Percentage(12),
            Constraint::Percentage(22),
            Constraint::Percentage(16),
            Constraint::Percentage(10),
        ],
    )
    .header(
        Row::new([
            "Worktree", "Branch", "Ports", "Database", "Compose", "State",
        ])
        .add_modifier(Modifier::UNDERLINED),
    )
    .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
    .block(
        Block::new()
            .borders(Borders::ALL)
            .title(" Worktrees ")
            .title_style(focus_style(Pane::Worktrees)),
    );
    f.render_stateful_widget(t, table, &mut wt_state);

    // Findings.
    let visible = app.visible_findings();
    let items: Vec<ListItem> = visible
        .iter()
        .map(|fd| {
            let who = fd
                .worktree_ids
                .iter()
                .map(|w| w.0.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let res = fd
                .resource
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{:<6}", fd.severity.label()),
                    sev_style(fd.severity),
                ),
                Span::raw(format!("{:<24} ", fd.code)),
                Span::raw(line(
                    &[who, res]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("  "),
                    120,
                )),
            ]))
        })
        .collect();
    let mut list_state = ListState::default();
    list_state.select(
        app.selected_finding
            .as_ref()
            .and_then(|k| visible.iter().position(|f| &f.key() == k)),
    );
    let title = format!(
        " Findings [{} errors / {} warnings]{} ",
        report.summary.errors,
        report.summary.warnings,
        if app.filter.is_empty() && !app.editing_filter {
            String::new()
        } else {
            format!(
                " filter: {}{}",
                line(&app.filter, 30),
                if app.editing_filter { "▏" } else { "" }
            )
        }
    );
    let list = List::new(items)
        .highlight_symbol("> ")
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .block(
            Block::new()
                .borders(Borders::ALL)
                .title(title)
                .title_style(focus_style(Pane::Findings)),
        );
    f.render_stateful_widget(list, findings, &mut list_state);

    // Evidence.
    let mut lines: Vec<Line> = Vec::new();
    if let Some(fd) = app.selected() {
        if let Some(e) = &fd.expected {
            lines.push(Line::from(format!(
                "Expected: {}",
                line(&e.to_string(), 200)
            )));
        }
        if let Some(o) = &fd.observed {
            lines.push(Line::from(format!(
                "Observed: {}",
                line(&o.to_string(), 200)
            )));
        }
        for ev in &fd.evidence {
            lines.push(Line::from(format!(
                "Evidence: {}",
                line(&evidence(ev), 200)
            )));
        }
        lines.push(Line::from(format!(
            "Confidence: {:?} · Action: {}",
            fd.confidence,
            line(&fd.suggestion, 200)
        )));
    } else {
        lines.push(Line::from("No finding selected."));
    }
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(Block::new().borders(Borders::TOP).title(" Details ")),
        detail,
    );
    f.render_widget(Paragraph::new(footer_line()), footer);

    if app.help {
        let w = area.width.min(64);
        let h = area.height.min(14);
        let popup = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - h) / 2,
            width: w,
            height: h,
        };
        f.render_widget(Clear, popup);
        let text = vec![
            Line::from("↑/↓ or k/j   move selection"),
            Line::from("Tab          switch between worktrees and findings"),
            Line::from("/            filter findings (Enter keeps, Esc clears)"),
            Line::from("r            refresh now (auto-refresh every 5 s)"),
            Line::from("?            toggle this help"),
            Line::from("q, Ctrl-C    quit"),
            Line::from(""),
            Line::from("States: OK active · IDLE nothing running · WARN/ERROR"),
            Line::from("findings · STALE missing/prunable · EXCLUDED no checks"),
        ];
        f.render_widget(
            Paragraph::new(text).block(Block::new().borders(Borders::ALL).title(" Help ")),
            popup,
        );
    }
}

/// Every database target is local, so the table shows the name, plus the
/// port when it is not PostgreSQL's default.
fn short_db(db: &str) -> &str {
    db.strip_prefix("localhost:5432/")
        .or_else(|| db.strip_prefix("localhost"))
        .unwrap_or(db)
}

fn header_line(app: &App, now: Instant) -> Line<'static> {
    let mut spans = vec![
        Span::styled(" FORVI ", Style::new().bold().reversed()),
        Span::raw("  "),
    ];
    if let Some(r) = &app.report {
        let s = &r.summary;
        spans.push(Span::raw(format!("{} worktrees · ", s.worktrees)));
        spans.push(Span::styled(
            format!("{} errors", s.errors),
            if s.errors > 0 {
                sev_style(Severity::Error)
            } else {
                Style::new()
            },
        ));
        spans.push(Span::raw(" · "));
        spans.push(Span::styled(
            format!("{} warnings", s.warnings),
            if s.warnings > 0 {
                sev_style(Severity::Warning)
            } else {
                Style::new()
            },
        ));
        spans.push(Span::raw(format!(" · {} unverified · ", s.unverified)));
        let status = match r.status {
            Status::Incomplete => Span::styled("INCOMPLETE", sev_style(Severity::Warning)),
            _ => Span::raw("complete"),
        };
        spans.push(status);
    }
    let age = app
        .last_completed
        .map(|t| format!(" · scanned {}s ago", now.duration_since(t).as_secs()))
        .unwrap_or_default();
    spans.push(Span::raw(age));
    if app.blocked {
        spans.push(Span::styled(
            " · collector blocked",
            sev_style(Severity::Warning),
        ));
    } else if app.scanning {
        spans.push(Span::raw(if app.report.is_some() {
            " · refreshing (stale)"
        } else {
            " · scanning"
        }));
    }
    if app.error.is_some() && app.report.is_some() {
        spans.push(Span::styled(
            " · last refresh failed",
            sev_style(Severity::Error),
        ));
    }
    Line::from(spans)
}

fn footer_line() -> Line<'static> {
    Line::from(" ↑↓/jk navigate   Tab switch pane   / filter   r refresh   ? help   q quit").dim()
}
