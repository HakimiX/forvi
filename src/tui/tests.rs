use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::app::{App, Effect, Event, Input, Pane, SeverityFilter, Subject};
use super::view;
use crate::model::Code;
use crate::report::Report;

fn report(cross: bool) -> Arc<Report> {
    Arc::new(crate::test_support::report(cross))
}

fn loaded(cross: bool) -> App {
    let mut app = App::new();
    let now = Instant::now();
    assert_eq!(
        app.update(Event::Tick { abandoned: 0 }, now),
        Effect::StartScan
    );
    app.update(Event::ScanDone(Ok(report(cross))), now);
    app
}

#[test]
fn first_tick_starts_one_scan_and_requests_coalesce() {
    let mut app = App::new();
    let t0 = Instant::now();
    assert_eq!(
        app.update(Event::Tick { abandoned: 0 }, t0),
        Effect::StartScan
    );
    assert_eq!(
        app.update(Event::Tick { abandoned: 0 }, t0),
        Effect::None,
        "never overlap"
    );
    assert_eq!(app.update(Event::Input(Input::Refresh), t0), Effect::None);
    assert!(app.pending_refresh);
    assert_eq!(
        app.update(Event::ScanDone(Ok(report(true))), t0),
        Effect::StartScan,
        "coalesced follow-up"
    );
    assert_eq!(
        app.update(Event::ScanDone(Ok(report(true))), t0),
        Effect::None
    );
}

#[test]
fn auto_refresh_after_completion_and_blocked_collectors() {
    let mut app = loaded(true);
    let done = app.last_completed.unwrap();
    assert_eq!(
        app.update(Event::Tick { abandoned: 0 }, done + Duration::from_secs(4)),
        Effect::None
    );
    assert_eq!(
        app.update(Event::Tick { abandoned: 1 }, done + Duration::from_secs(6)),
        Effect::None
    );
    assert!(app.blocked);
    assert_eq!(
        app.update(Event::Tick { abandoned: 0 }, done + Duration::from_secs(6)),
        Effect::StartScan
    );
}

#[test]
fn selection_survives_refresh_by_stable_key() {
    let mut app = loaded(true);
    let first = app.selected_finding.clone().unwrap();
    app.update(Event::Input(Input::Focus(Pane::Findings)), Instant::now());
    app.update(Event::Input(Input::Down), Instant::now());
    let second = app.selected_finding.clone().unwrap();
    assert_ne!(first, second);
    app.scanning = true;
    app.update(Event::ScanDone(Ok(report(true))), Instant::now());
    assert_eq!(app.selected_finding.as_ref(), Some(&second));
    // The selected finding disappears: fall back to the first row.
    app.scanning = true;
    app.update(Event::ScanDone(Ok(report(false))), Instant::now());
    assert!(app.selected_finding.is_some());
    assert!(
        !app.selected_finding
            .as_ref()
            .unwrap()
            .starts_with("DB_CROSS")
    );
}

#[test]
fn filter_help_tab_and_quit() {
    let mut app = loaded(true);
    let now = Instant::now();
    app.update(Event::Input(Input::Filter), now);
    for c in "idle".chars() {
        app.update(Event::Input(Input::Char(c)), now);
    }
    app.update(Event::Input(Input::Enter), now);
    assert!(
        app.visible_findings()
            .iter()
            .all(|f| f.code == Code::PortIdle)
    );
    app.update(Event::Input(Input::Esc), now);
    assert!(app.visible_findings().len() > 2);
    app.update(Event::Input(Input::Help), now);
    assert!(app.help);
    app.update(Event::Input(Input::Help), now);
    assert!(!app.help);
    assert_eq!(app.focus, Pane::Findings, "filtering focuses Findings");
    app.update(Event::Input(Input::NextPane), now);
    assert_eq!(app.focus, Pane::Details);
    assert_eq!(app.update(Event::Input(Input::Quit), now), Effect::Quit);
}

#[test]
fn panes_cycle_and_details_follow_the_last_list() {
    let mut app = loaded(true);
    let now = Instant::now();
    let input = |app: &mut App, i: Input| {
        app.update(Event::Input(i), now);
    };
    assert_eq!(
        (app.focus, app.subject),
        (Pane::Worktrees, Subject::Worktree)
    );
    input(&mut app, Input::NextPane);
    assert_eq!((app.focus, app.subject), (Pane::Findings, Subject::Finding));
    input(&mut app, Input::NextPane);
    assert_eq!(app.focus, Pane::Details);
    input(&mut app, Input::NextPane);
    assert_eq!(app.focus, Pane::Worktrees);
    input(&mut app, Input::PrevPane);
    assert_eq!(app.focus, Pane::Details);
    assert_eq!(
        app.subject,
        Subject::Worktree,
        "Details keeps the last subject"
    );
    input(&mut app, Input::Esc);
    assert_eq!(
        app.focus,
        Pane::Worktrees,
        "Esc returns to the subject's list"
    );
    input(&mut app, Input::Focus(Pane::Findings));
    input(&mut app, Input::Enter);
    assert_eq!((app.focus, app.subject), (Pane::Details, Subject::Finding));
    input(&mut app, Input::Left);
    assert_eq!(app.focus, Pane::Findings);
    input(&mut app, Input::Bottom);
    let last = app.visible_findings().last().unwrap().key();
    assert_eq!(app.selected_finding, Some(last));
    input(&mut app, Input::Top);
    let first = app.visible_findings()[0].key();
    assert_eq!(app.selected_finding, Some(first));
}

#[test]
fn clicks_map_through_the_layout_to_rows() {
    let mut app = loaded(true);
    let area = ratatui::layout::Rect::new(0, 0, 140, 40);
    let areas = view::layout(area, &app);
    app.sync_viewport(view::viewport(&areas, &app));
    let now = Instant::now();
    // Second worktree row: border, column header, first row, second row.
    let y = areas.worktrees.y + 3;
    let click = view::click(&areas, &app, areas.worktrees.x + 4, y).unwrap();
    assert_eq!(
        click,
        Input::Click {
            pane: Pane::Worktrees,
            row: Some(1)
        }
    );
    app.update(Event::Input(click.clone()), now);
    assert_eq!(app.selected_worktree.as_deref(), Some("app.auth"));
    assert_eq!(app.focus, Pane::Worktrees);
    app.update(Event::Input(click), now);
    assert_eq!(
        app.focus,
        Pane::Details,
        "clicking the selection inspects it"
    );
    // A finding row, then the empty space below the list.
    let f = areas.findings;
    let click = view::click(&areas, &app, f.x + 4, f.y + 2).unwrap();
    app.update(Event::Input(click), now);
    assert_eq!(app.focus, Pane::Findings);
    assert_eq!(app.selected_finding_index(), Some(1));
    assert_eq!(
        view::click(&areas, &app, f.x + 4, f.y + f.height - 2),
        Some(Input::Click {
            pane: Pane::Findings,
            row: None
        })
    );
    // Footer hints are clickable.
    let footer = areas.footer;
    let hit = (footer.x..footer.x + footer.width)
        .filter_map(|x| view::click(&areas, &app, x, footer.y))
        .any(|i| i == Input::Help);
    assert!(hit);
}

#[test]
fn severity_filter_and_detail_scroll_clamp() {
    let mut app = loaded(true);
    let now = Instant::now();
    let all = app.visible_findings().len();
    app.update(Event::Input(Input::Severity), now);
    assert_eq!(app.severity, SeverityFilter::Warnings);
    app.update(Event::Input(Input::Severity), now);
    assert!(
        app.visible_findings()
            .iter()
            .all(|f| f.severity == crate::model::Severity::Error)
    );
    assert!(app.visible_findings().len() < all);
    app.update(Event::Input(Input::Esc), now);
    assert_eq!(app.severity, SeverityFilter::All);

    let area = ratatui::layout::Rect::new(0, 0, 80, 24);
    let areas = view::layout(area, &app);
    let vp = view::viewport(&areas, &app);
    app.sync_viewport(vp);
    app.update(Event::Input(Input::Focus(Pane::Details)), now);
    for _ in 0..500 {
        app.update(Event::Input(Input::Down), now);
    }
    assert_eq!(
        app.detail_scroll,
        vp.details_content.saturating_sub(vp.details),
        "scrolling stops at the last line"
    );
}

#[test]
fn zero_findings_never_reads_as_verified_without_checks() {
    let mut r = crate::test_support::report(false);
    r.findings.clear();
    r.summary = Default::default();
    let mut healthy = App::new();
    healthy.update(Event::ScanDone(Ok(Arc::new(r.clone()))), Instant::now());
    let out = render(&mut healthy, 120, 30);
    assert!(out.contains("No isolation problems"), "{out}");
    assert!(out.contains("✓ isolated"));

    r.checks = Default::default();
    let mut unconfigured = App::new();
    unconfigured.update(Event::ScanDone(Ok(Arc::new(r))), Instant::now());
    let out = render(&mut unconfigured, 120, 30);
    assert!(out.contains("Nothing to verify yet"), "{out}");
    assert!(out.contains("nothing configured to verify"));
    assert!(!out.contains("✓ isolated"));
}

#[test]
fn failed_refresh_keeps_previous_snapshot() {
    let mut app = loaded(true);
    app.scanning = true;
    let boom = super::app::Failure {
        kind: "timeout",
        message: "boom".into(),
    };
    app.update(Event::ScanDone(Err(boom.clone())), Instant::now());
    assert!(app.report.is_some());
    assert_eq!(app.error, Some(boom));
}

/// Render one frame the way the event loop does: measure, sync, draw.
fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let areas = view::layout(ratatui::layout::Rect::new(0, 0, w, h), app);
    app.sync_viewport(view::viewport(&areas, app));
    let now = app.last_completed.unwrap_or(app.born);
    term.draw(|f| view::render(f, app, now)).unwrap();
    let buf = term.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buf.area.height {
        let line: String = (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("FORVI_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        expected == actual,
        "golden {name} differs; rerun with FORVI_BLESS=1\n{actual}"
    );
}

#[test]
fn golden_layouts() {
    golden("tui-loading-80x24.txt", &render(&mut App::new(), 80, 24));
    let mut app = loaded(true);
    golden("tui-populated-120x40.txt", &render(&mut app, 120, 40));
    golden("tui-populated-100x30.txt", &render(&mut app, 100, 30));
    app.update(Event::Input(Input::Focus(Pane::Findings)), Instant::now());
    golden("tui-finding-140x36.txt", &render(&mut app, 140, 36));
    app.help = true;
    golden("tui-help-100x40.txt", &render(&mut app, 100, 40));
    app.help = false;
    app.scanning = true;
    golden("tui-refreshing-80x24.txt", &render(&mut app, 80, 24));
    golden("tui-small-40x10.txt", &render(&mut app, 40, 10));
}

#[test]
fn missing_configuration_onboards_instead_of_failing() {
    let mut app = App::new();
    let failure = super::app::Failure {
        kind: "config_not_found",
        message: "forvi: no configuration found at /r/.forvi.toml\nRun `forvi init`.".into(),
    };
    app.update(Event::ScanDone(Err(failure)), Instant::now());
    let out = render(&mut app, 100, 30);
    assert!(out.contains("Set up Forvi"), "{out}");
    assert!(out.contains("forvi init"));
    assert!(!out.contains("Scan failed"));
    assert!(!out.contains("\\u{a}"), "newlines render as lines");
}

#[test]
fn findings_sharing_code_worktree_and_resource_have_distinct_keys() {
    use crate::model::{Confidence, Finding, Val};
    let mut a = Finding::new(Code::WorktreeStale, Confidence::Confirmed);
    let mut b = a.clone();
    a.observed = Some(Val::Text {
        text: "pin path /a is not a registered worktree".into(),
    });
    b.observed = Some(Val::Text {
        text: "pin path /b is not a registered worktree".into(),
    });
    assert_ne!(a.key(), b.key());
}

#[test]
fn every_terminal_size_renders_without_panicking() {
    let mut app = loaded(true);
    let now = Instant::now();
    for state in 0..4 {
        match state {
            1 => {
                app.update(Event::Input(Input::Focus(Pane::Findings)), now);
            }
            2 => {
                app.update(Event::Input(Input::Focus(Pane::Details)), now);
            }
            3 => app.help = true,
            _ => {}
        }
        for w in (1..=200).step_by(13) {
            for h in (1..=60).step_by(3) {
                let out = render(&mut app, w, h);
                assert!(!out.is_empty());
                let areas = view::layout(ratatui::layout::Rect::new(0, 0, w, h), &app);
                for (x, y) in [(0, 0), (w / 2, h / 2), (w - 1, h - 1)] {
                    let _ = view::click(&areas, &app, x, y);
                }
            }
        }
    }
}
