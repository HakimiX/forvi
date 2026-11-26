use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::app::{App, Effect, Event, Input, Pane};
use super::view;
use crate::model::*;
use crate::report::{self, Report};
use crate::snapshot::Snapshot;

fn report(cross: bool) -> Arc<Report> {
    let cfg = "version = 1\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n[database]\nenv = \"DATABASE_URL\"\n";
    let config = crate::config::parse(cfg, Path::new("/w/app")).unwrap();
    let wt = |name: &str| Worktree {
        id: WorktreeId(name.into()),
        path: PathBuf::from("/w").join(name),
        primary: name == "app",
        head: Some("abc".into()),
        branch: Some(name.into()),
        detached: false,
        locked: None,
        prunable: None,
        disk: DiskState::Present,
        excluded: None,
    };
    let env = |port: u16, db: &str| {
        let mut e = WorktreeEnv {
            files: vec![EnvFileObs {
                file: ".env".into(),
                state: EnvFileState::Read {
                    id: FileId {
                        dev: 1,
                        ino: port as u64,
                    },
                },
            }],
            ..Default::default()
        };
        e.ports.insert(
            "web".into(),
            Observed::Value {
                value: port,
                source: Source {
                    file: ".env".into(),
                    line: 1,
                    key: "PORT".into(),
                },
            },
        );
        e.database = Some(Observed::Value {
            value: DbTarget {
                port: 5432,
                name: db.into(),
            },
            source: Source {
                file: ".env".into(),
                line: 2,
                key: "DATABASE_URL".into(),
            },
        });
        e
    };
    let ok = || CollectorStatus::new(CoverageState::Complete, true);
    let snap = Snapshot {
        config,
        worktrees: vec![wt("app"), wt("app.auth")],
        env: [
            (WorktreeId("app".into()), env(3000, "main")),
            (
                WorktreeId("app.auth".into()),
                env(3001, if cross { "main" } else { "auth" }),
            ),
        ]
        .into_iter()
        .collect(),
        listeners: vec![],
        containers: vec![],
        coverage: Coverage {
            git: ok(),
            config: ok(),
            env: ok(),
            ports: ok(),
            docker: ok(),
        },
    };
    Arc::new(report::build(&snap, false, 0))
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
    app.update(Event::Input(Input::Tab), now);
    assert_eq!(app.focus, Pane::Worktrees);
    assert_eq!(app.update(Event::Input(Input::Quit), now), Effect::Quit);
}

#[test]
fn failed_refresh_keeps_previous_snapshot() {
    let mut app = loaded(true);
    app.scanning = true;
    app.update(Event::ScanDone(Err("boom".into())), Instant::now());
    assert!(app.report.is_some());
    assert_eq!(app.error.as_deref(), Some("boom"));
}

fn render(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let now = app.last_completed.unwrap_or_else(Instant::now);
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
    golden("tui-loading-80x24.txt", &render(&App::new(), 80, 24));
    let mut app = loaded(true);
    golden("tui-populated-120x40.txt", &render(&app, 120, 40));
    app.help = true;
    golden("tui-help-80x24.txt", &render(&app, 80, 24));
    app.help = false;
    app.scanning = true;
    golden("tui-refreshing-80x24.txt", &render(&app, 80, 24));
    golden("tui-small-40x10.txt", &render(&app, 40, 10));
}
