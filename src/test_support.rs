//! Shared fixtures for unit tests.

use std::path::{Path, PathBuf};

use crate::model::*;
use crate::report::{self, Report};
use crate::snapshot::Snapshot;

/// A small two-worktree report; `cross` makes both worktrees share a database.
pub fn report(cross: bool) -> Report {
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
        engine_proxies: vec![],
        coverage: Coverage {
            git: ok(),
            config: ok(),
            env: ok(),
            ports: ok(),
            docker: ok(),
        },
    };
    report::build(&snap, false, 0)
}
