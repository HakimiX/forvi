//! Pure rule evaluation benchmark (PRD §9): 100 worktrees, 1,000 resources.
//! Run with `cargo bench --bench rules`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use forvi::model::*;
use forvi::report;
use forvi::snapshot::Snapshot;

fn snapshot() -> Snapshot {
    let cfg = "version = 1\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n[[ports]]\nname = \"api\"\nenv = \"API_PORT\"\n[database]\nenv = \"DATABASE_URL\"\n[compose]\nextra_projects = [\"{project}-*\"]\n";
    let config = forvi::config::parse(cfg, Path::new("/w/app")).unwrap();
    let mut worktrees = Vec::new();
    let mut env = BTreeMap::new();
    let mut listeners = Vec::new();
    let mut containers = Vec::new();
    for i in 0..100u16 {
        let name = if i == 0 {
            "app".to_owned()
        } else {
            format!("app.w{i}")
        };
        let path = PathBuf::from("/w").join(&name);
        worktrees.push(Worktree {
            id: WorktreeId(name.clone()),
            path: path.clone(),
            primary: i == 0,
            head: None,
            branch: Some(name.clone()),
            detached: false,
            locked: None,
            prunable: None,
            disk: DiskState::Present,
            excluded: None,
        });
        let src = |k: &str| Source {
            file: ".env".into(),
            line: 1,
            key: k.into(),
        };
        let mut e = WorktreeEnv {
            files: vec![EnvFileObs {
                file: ".env".into(),
                state: EnvFileState::Read {
                    id: FileId {
                        dev: 1,
                        ino: i as u64,
                    },
                },
            }],
            ..Default::default()
        };
        // Every 10th worktree collides with its neighbour.
        let web = 3000 + i - u16::from(i % 10 == 9);
        e.ports.insert(
            "web".into(),
            Observed::Value {
                value: web,
                source: src("PORT"),
            },
        );
        e.ports.insert(
            "api".into(),
            Observed::Value {
                value: 4000 + i,
                source: src("API_PORT"),
            },
        );
        e.database = Some(Observed::Value {
            value: DbTarget {
                port: 5432,
                name: format!("db{}", i / 2),
            },
            source: src("DATABASE_URL"),
        });
        e.compose_project = Some(Observed::Value {
            value: format!("p{i}"),
            source: src("COMPOSE_PROJECT_NAME"),
        });
        env.insert(WorktreeId(name.clone()), e);
        for port in [web, 4000 + i, 9000 + i, 9500 + i] {
            listeners.push(Listener {
                family: Family::Tcp4,
                addr: Some("127.0.0.1".parse().unwrap()),
                port,
                binder: Some(Proc {
                    pid: 1000 + port as u32,
                    name: Some("node".into()),
                    status: ProcStatus::Alive,
                    cwd: Some(PathObs::Live(path.join("srv"))),
                }),
                holders: Holders::Confirmed(vec![Proc {
                    pid: 1000 + port as u32,
                    name: None,
                    status: ProcStatus::Alive,
                    cwd: Some(PathObs::Live(path.join("srv"))),
                }]),
            });
        }
        for s in 0..4 {
            containers.push(Container {
                id: format!("c{i}-{s}"),
                name: format!("p{i}-svc{s}-1"),
                running: s % 2 == 0,
                compose: Some(ComposeLabels {
                    project: if s == 3 {
                        format!("p{i}-test-1")
                    } else {
                        format!("p{i}")
                    },
                    service: None,
                    working_dir: Some(PathObs::Live(path.clone())),
                }),
                published: vec![],
            });
        }
    }
    let ok = || CollectorStatus::new(CoverageState::Complete, true);
    Snapshot {
        config,
        worktrees,
        env,
        listeners,
        containers,
        engine_proxies: vec![],
        coverage: Coverage {
            git: ok(),
            config: ok(),
            env: ok(),
            ports: ok(),
            docker: ok(),
        },
    }
}

fn main() {
    let snap = snapshot();
    let resources = snap.listeners.len() + snap.containers.len() + snap.worktrees.len() * 4;
    for _ in 0..30 {
        std::hint::black_box(report::build(&snap, false, 0));
    }
    let mut samples: Vec<f64> = (0..200)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(report::build(&snap, false, 0));
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| samples[((samples.len() as f64 - 1.0) * p).round() as usize];
    let r = report::build(&snap, false, 0);
    println!(
        "rules: {} worktrees, ~{} resources, {} findings — p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        snap.worktrees.len(),
        resources,
        r.findings.len(),
        pct(0.5),
        pct(0.95),
        pct(1.0)
    );
}
