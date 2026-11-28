//! Scenario tests for rule evaluation. Each rule code has positive and
//! negative cases; review regressions (X3, X5, H3) are named explicitly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::evaluate;
use crate::config;
use crate::model::*;
use crate::report;
use crate::snapshot::Snapshot;

const BASE: &str = "/w";

fn wt(name: &str) -> Worktree {
    Worktree {
        id: WorktreeId(name.into()),
        path: PathBuf::from(BASE).join(name),
        primary: name == "app",
        head: Some("abc".into()),
        branch: Some(name.into()),
        detached: false,
        locked: None,
        prunable: None,
        disk: DiskState::Present,
        excluded: None,
    }
}

fn src(key: &str, line: u32) -> Source {
    Source {
        file: ".env".into(),
        line,
        key: key.into(),
    }
}

fn port(p: u16) -> Observed<u16> {
    Observed::Value {
        value: p,
        source: src("PORT", 1),
    }
}

fn db(port: u16, name: &str) -> Observed<DbTarget> {
    Observed::Value {
        value: DbTarget {
            port,
            name: name.into(),
        },
        source: src("DATABASE_URL", 2),
    }
}

fn project(p: &str) -> Observed<String> {
    Observed::Value {
        value: p.into(),
        source: src("COMPOSE_PROJECT_NAME", 3),
    }
}

fn env(
    p: Option<Observed<u16>>,
    d: Option<Observed<DbTarget>>,
    c: Option<Observed<String>>,
) -> WorktreeEnv {
    let mut e = WorktreeEnv {
        files: vec![EnvFileObs {
            file: ".env".into(),
            state: EnvFileState::Read {
                id: FileId {
                    dev: 1,
                    ino: rand_ino(),
                },
            },
        }],
        ..Default::default()
    };
    if let Some(p) = p {
        e.ports.insert("web".into(), p);
    }
    e.database = d;
    e.compose_project = c;
    e
}

fn rand_ino() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(100);
    N.fetch_add(1, Ordering::SeqCst)
}

fn complete(required: bool) -> CollectorStatus {
    CollectorStatus::new(CoverageState::Complete, required)
}

const CFG: &str = r#"
version = 1
worktree_roots = ["../app.*"]
[[ports]]
name = "web"
env = "PORT"
[database]
env = "DATABASE_URL"
[compose]
extra_projects = ["{project}-*"]
"#;

fn snap(cfg: &str, worktrees: Vec<Worktree>, envs: Vec<(&str, WorktreeEnv)>) -> Snapshot {
    let config = config::parse(cfg, &Path::new(BASE).join("app")).unwrap();
    Snapshot {
        config,
        worktrees,
        env: envs
            .into_iter()
            .map(|(k, v)| (WorktreeId(k.into()), v))
            .collect::<BTreeMap<_, _>>(),
        listeners: Vec::new(),
        containers: Vec::new(),
        engine_proxies: Vec::new(),
        coverage: Coverage {
            git: complete(true),
            config: complete(true),
            env: complete(true),
            ports: complete(true),
            docker: complete(true),
        },
    }
}

fn proc_in(pid: u32, cwd: PathObs) -> Proc {
    Proc {
        pid,
        name: Some("node".into()),
        status: ProcStatus::Alive,
        cwd: Some(cwd),
    }
}

fn live(p: &str) -> PathObs {
    PathObs::Live(PathBuf::from(p))
}

fn listener(p: u16, binder: Option<Proc>, holders: Holders) -> Listener {
    Listener {
        family: Family::Tcp4,
        addr: Some("127.0.0.1".parse().unwrap()),
        port: p,
        binder,
        holders,
    }
}

fn container(
    name: &str,
    project: &str,
    wd: Option<PathObs>,
    running: bool,
    published: &[u16],
) -> Container {
    Container {
        id: format!("id-{name}"),
        name: name.into(),
        running,
        compose: Some(ComposeLabels {
            project: project.into(),
            service: Some("web".into()),
            working_dir: wd,
        }),
        published: published
            .iter()
            .map(|p| Published {
                addr: None,
                port: *p,
            })
            .collect(),
    }
}

fn codes(s: &Snapshot) -> Vec<Code> {
    evaluate(s).findings.iter().map(|f| f.code).collect()
}

fn has(s: &Snapshot, code: Code) -> bool {
    codes(s).contains(&code)
}

fn clean() -> Snapshot {
    snap(
        CFG,
        vec![wt("app"), wt("app.auth"), wt("app.pay")],
        vec![
            (
                "app",
                env(
                    Some(port(3000)),
                    Some(db(5432, "main")),
                    Some(project("app-main")),
                ),
            ),
            (
                "app.auth",
                env(
                    Some(port(3001)),
                    Some(db(5433, "auth")),
                    Some(project("app-auth")),
                ),
            ),
            (
                "app.pay",
                env(
                    Some(port(3002)),
                    Some(db(5434, "pay")),
                    Some(project("app-pay")),
                ),
            ),
        ],
    )
}

#[test]
fn clean_report_passes() {
    let s = clean();
    let r = report::build(&s, false, 0);
    let non_info: Vec<_> = r
        .findings
        .iter()
        .filter(|f| f.severity != Severity::Info)
        .collect();
    assert!(non_info.is_empty(), "{non_info:#?}");
    assert_eq!(r.status, report::Status::Pass);
    assert!(r.findings.iter().all(|f| f.code == Code::PortIdle));
}

#[test]
fn port_duplicate_suppresses_ownership() {
    let mut s = clean();
    s.env
        .get_mut(&WorktreeId("app.pay".into()))
        .unwrap()
        .ports
        .insert("web".into(), port(3001));
    s.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.pay"))),
        Holders::NotChecked,
    ));
    let c = codes(&s);
    assert!(c.contains(&Code::PortDuplicate));
    assert!(!c.contains(&Code::PortWrongOwner) && !c.contains(&Code::PortOwnerSuspected));
}

#[test]
fn wrong_owner_requires_confirmed_holder() {
    let mut s = clean();
    // Weak: binder only.
    s.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.pay/web"))),
        Holders::NotChecked,
    ));
    assert!(has(&s, Code::PortOwnerSuspected));
    assert!(!has(&s, Code::PortWrongOwner));
    // Strong: holders confirmed.
    s.listeners[0].holders = Holders::Confirmed(vec![proc_in(6, live("/w/app.pay/web"))]);
    let r = evaluate(&s);
    let f = r
        .findings
        .iter()
        .find(|f| f.code == Code::PortWrongOwner)
        .expect("wrong owner");
    assert_eq!(
        f.worktree_ids,
        vec![WorktreeId("app.auth".into()), WorktreeId("app.pay".into())]
    );
    assert_eq!(f.confidence, Confidence::Inferred);
    // Confirmation failed: stays a warning.
    s.listeners[0].holders = Holders::CheckFailed(ErrKind::Timeout);
    assert!(has(&s, Code::PortOwnerSuspected) && !has(&s, Code::PortWrongOwner));
}

#[test]
fn own_listener_clears_and_marks_active() {
    let mut s = clean();
    s.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.auth"))),
        Holders::NotChecked,
    ));
    let e = evaluate(&s);
    assert!(e.findings.iter().all(|f| f.severity == Severity::Info));
    assert!(e.active.contains(&WorktreeId("app.auth".into())));
    assert!(
        !e.findings
            .iter()
            .any(|f| f.code == Code::PortIdle && f.worktree_ids[0].0 == "app.auth")
    );
}

#[test]
fn undeclared_listeners_are_attributed_resources() {
    let mut s = clean();
    // Port 4999 is in no worktree's env: still shown as app.auth's server.
    s.listeners.push(listener(
        4999,
        Some(proc_in(7, live("/w/app.auth/services/api"))),
        Holders::NotChecked,
    ));
    let e = evaluate(&s);
    let r = e
        .resources
        .iter()
        .find(|r| r.id.to_string() == "listener:127.0.0.1:4999")
        .expect("listener resource");
    assert_eq!(r.owner, Some(WorktreeId("app.auth".into())));
    assert_eq!(r.state, ResourceState::Owned);
    assert_eq!(r.confidence, Confidence::Inferred, "holder not confirmed");
    assert!(r.detail.contains("PID 7"), "{}", r.detail);
    assert!(e.findings.iter().all(|f| f.severity == Severity::Info));
}

#[test]
fn unknown_owner_for_other_users_and_dead_binders() {
    for status in [ProcStatus::Denied, ProcStatus::Exited, ProcStatus::Reused] {
        let mut s = clean();
        let mut p = proc_in(5, live("/w/app.auth"));
        p.status = status;
        s.listeners
            .push(listener(3001, Some(p), Holders::NotChecked));
        assert!(has(&s, Code::PortOwnerUnknown), "{status:?}");
        assert!(
            !evaluate(&s).active.contains(&WorktreeId("app.auth".into())),
            "never owned: {status:?}"
        );
    }
}

#[test]
fn x5_confirmed_child_holder_establishes_owner() {
    let mut s = clean();
    let mut dead = proc_in(5, live("/w/app.auth"));
    dead.status = ProcStatus::Exited;
    s.listeners.push(listener(
        3001,
        Some(dead),
        Holders::Confirmed(vec![proc_in(9, live("/w/app.auth/srv"))]),
    ));
    let e = evaluate(&s);
    assert!(e.active.contains(&WorktreeId("app.auth".into())));
    assert!(
        !e.findings
            .iter()
            .any(|f| matches!(f.code, Code::PortOwnerUnknown | Code::PortWrongOwner))
    );
}

#[test]
fn x3_orphan_process_from_deleted_nested_worktree() {
    let mut s = clean();
    s.listeners.push(listener(
        3000,
        Some(proc_in(
            5,
            PathObs::Deleted("/w/app/.claude/worktrees/agent-1".into()),
        )),
        Holders::NotChecked,
    ));
    s.listeners.push(listener(
        4999,
        Some(proc_in(
            6,
            PathObs::Deleted("/w/app/.claude/worktrees/agent-2".into()),
        )),
        Holders::NotChecked,
    ));
    let e = evaluate(&s);
    let orphans: Vec<_> = e
        .findings
        .iter()
        .filter(|f| f.code == Code::OrphanProcess)
        .collect();
    assert_eq!(orphans.len(), 2);
    let on_3000 = orphans
        .iter()
        .find(|f| {
            f.resource
                == Some(ResourceId::Listener {
                    addr: "127.0.0.1".into(),
                    port: 3000,
                })
        })
        .unwrap();
    assert_eq!(
        on_3000.worktree_ids,
        vec![WorktreeId("app".into())],
        "claimant of port 3000 is named"
    );
    assert!(
        !e.active.contains(&WorktreeId("app".into())),
        "never attributed to the primary"
    );
    assert!(!e.findings.iter().any(|f| f.code == Code::PortOwnerUnknown));
    // A deleted path outside every root is ignored.
    let mut s2 = clean();
    s2.listeners.push(listener(
        4000,
        Some(proc_in(7, PathObs::Deleted("/tmp/x".into()))),
        Holders::NotChecked,
    ));
    assert!(!has(&s2, Code::OrphanProcess));
}

#[test]
fn port_config_mismatch_from_pin() {
    let cfg = format!("{CFG}\n[[pin]]\npath = \".\"\nports = {{ web = 3999 }}\n");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    assert!(has(&s, Code::PortConfigMismatch));
}

#[test]
fn pinned_port_needs_no_env_value() {
    let cfg = format!("{CFG}\n[[pin]]\npath = \".\"\nports = {{ web = 3000 }}\n");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    let app = WorktreeId("app".into());
    s.env
        .get_mut(&app)
        .unwrap()
        .ports
        .insert("web".into(), Observed::Missing);
    let e = evaluate(&s);
    assert!(
        !e.findings
            .iter()
            .any(|f| f.code == Code::ConfigValueUnverified && f.worktree_ids == vec![app.clone()]),
        "the pin supplies the port"
    );
    assert!(
        e.resolution
            .get(&app)
            .unwrap()
            .ports
            .iter()
            .any(|p| p.port == 3000)
    );
    // A fully pinned worktree needs no env file at all.
    let cfg_db = format!(
        "{CFG}\n[[pin]]\npath = \".\"\nports = {{ web = 3000 }}\ndatabase = {{ host = \"localhost\", port = 5432, name = \"app_main\" }}\ncompose_project = \"app-main\"\n"
    );
    s.config = config::parse(&cfg_db, &Path::new(BASE).join("app")).unwrap();
    let bare = s.env.get_mut(&app).unwrap();
    bare.files.clear();
    bare.ports.insert("web".into(), Observed::Missing);
    bare.database = Some(Observed::Missing);
    bare.compose_project = Some(Observed::Missing);
    let e = evaluate(&s);
    assert!(
        !e.findings
            .iter()
            .any(|f| f.code == Code::ConfigValueUnverified && f.worktree_ids == vec![app.clone()]),
        "{:?}",
        e.findings
    );
    // Without the pin, the missing value is reported.
    s.config = config::parse(CFG, &Path::new(BASE).join("app")).unwrap();
    assert!(
        evaluate(&s)
            .findings
            .iter()
            .any(|f| f.code == Code::ConfigValueUnverified)
    );
}

#[test]
fn bind_semantics() {
    let cfg = CFG.replace("env = \"PORT\"", "env = \"PORT\"\nbind = \"127.0.0.2\"");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    s.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.auth"))),
        Holders::NotChecked,
    ));
    let e = evaluate(&s);
    assert!(
        e.findings
            .iter()
            .any(|f| f.code == Code::PortIdle && f.worktree_ids[0].0 == "app.auth")
    );
    assert!(!e.findings.iter().any(|f| f.severity == Severity::Error));
}

#[test]
fn shared_port_skips_duplicates() {
    let cfg = format!("shared_ports = [6379]\n{CFG}").replacen("version = 1\n", "", 1);
    let cfg = format!("version = 1\n{cfg}");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    for w in ["app", "app.auth"] {
        s.env
            .get_mut(&WorktreeId(w.into()))
            .unwrap()
            .ports
            .insert("web".into(), port(6379));
    }
    let c = codes(&s);
    assert!(c.contains(&Code::SharedResource));
    assert!(!c.contains(&Code::PortDuplicate));
}

#[test]
fn db_cross_worktree_and_suppressed_mismatch() {
    let mut s = clean();
    s.env
        .get_mut(&WorktreeId("app.auth".into()))
        .unwrap()
        .database = Some(db(5434, "pay"));
    let e = evaluate(&s);
    let f = e
        .findings
        .iter()
        .find(|f| f.code == Code::DbCrossWorktree)
        .unwrap();
    assert_eq!(
        f.worktree_ids,
        vec![WorktreeId("app.auth".into()), WorktreeId("app.pay".into())]
    );
    assert_eq!(
        e.findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count(),
        1
    );
}

#[test]
fn db_duplicate_pins_and_target_mismatch() {
    let cfg = format!(
        "{CFG}\n[[pin]]\npath = \".\"\ndatabase = {{ host = \"localhost\", name = \"main\" }}\n[[pin]]\npath = \"../app.auth\"\ndatabase = {{ host = \"localhost\", name = \"main\" }}\n"
    );
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    assert!(has(&s, Code::DbDuplicate));

    let cfg = format!(
        "{CFG}\n[[pin]]\npath = \"../app.pay\"\ndatabase = {{ host = \"localhost\", port = 5999, name = \"pay\" }}\n"
    );
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    assert!(has(&s, Code::DbTargetMismatch));
}

#[test]
fn compose_duplicate_config_and_runtime() {
    let mut s = clean();
    s.env
        .get_mut(&WorktreeId("app.pay".into()))
        .unwrap()
        .compose_project = Some(project("app-auth"));
    assert!(has(&s, Code::ComposeDuplicate));

    let mut s = clean();
    s.containers.push(container(
        "x-1",
        "shared-name",
        Some(live("/w/app.auth")),
        true,
        &[],
    ));
    s.containers.push(container(
        "x-2",
        "shared-name",
        Some(live("/w/app.pay")),
        true,
        &[],
    ));
    let e = evaluate(&s);
    let f = e
        .findings
        .iter()
        .find(|f| f.code == Code::ComposeDuplicate)
        .expect("runtime duplicate");
    assert_eq!(f.worktree_ids.len(), 2);
}

#[test]
fn compose_project_mismatch_runtime_and_config() {
    let mut s = clean();
    s.containers.push(container(
        "app-auth-db-1",
        "app-auth",
        Some(live("/w/app.pay")),
        true,
        &[],
    ));
    let e = evaluate(&s);
    let f = e
        .findings
        .iter()
        .find(|f| f.code == Code::ComposeProjectMismatch)
        .unwrap();
    assert_eq!(f.worktree_ids[0].0, "app.pay");

    let cfg = format!("{CFG}\n[[pin]]\npath = \"../app.auth\"\ncompose_project = \"other\"\n");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    assert!(has(&s, Code::ComposeProjectMismatch));
}

#[test]
fn h3_secondary_stacks_are_not_errors() {
    let mut s = clean();
    s.containers.push(container(
        "app-auth-web-1",
        "app-auth",
        Some(live("/w/app.auth")),
        true,
        &[],
    ));
    s.containers.push(container(
        "t-1",
        "app-auth-test-1f2e",
        Some(live("/w/app.auth")),
        true,
        &[],
    ));
    s.containers.push(container(
        "r-1",
        "restore-9c",
        Some(live("/w/app.auth")),
        false,
        &[],
    ));
    let e = evaluate(&s);
    assert!(
        e.findings.iter().all(|f| f.severity != Severity::Error),
        "{:#?}",
        e.findings
    );
}

#[test]
fn compose_owner_findings() {
    let mut s = clean();
    s.containers.push(container(
        "o-1",
        "app-auth",
        Some(live("/elsewhere")),
        true,
        &[],
    ));
    s.containers.push(container(
        "o-2",
        "app-pay",
        Some(PathObs::Inaccessible(ErrKind::PermissionDenied)),
        true,
        &[],
    ));
    s.containers.push(container(
        "u-1",
        "unrelated",
        Some(live("/elsewhere")),
        true,
        &[],
    ));
    let c = codes(&s);
    assert!(c.contains(&Code::ComposeOwnerSuspected));
    assert!(c.contains(&Code::ComposeOwnerUnknown));
    assert_eq!(
        c.iter()
            .filter(|c| **c == Code::ComposeOwnerSuspected)
            .count(),
        1,
        "unrelated ignored"
    );
}

#[test]
fn orphan_containers() {
    let mut s = clean();
    s.containers.push(container(
        "old-1",
        "app-old",
        Some(PathObs::Deleted("/w/app.old".into())),
        false,
        &[],
    ));
    s.containers.push(container(
        "nested-1",
        "agent",
        Some(PathObs::Deleted("/w/app/.claude/worktrees/a".into())),
        true,
        &[],
    ));
    s.containers.push(container(
        "far-1",
        "x",
        Some(PathObs::Deleted("/tmp/gone".into())),
        false,
        &[],
    ));
    let e = evaluate(&s);
    assert_eq!(
        e.findings
            .iter()
            .filter(|f| f.code == Code::OrphanContainer)
            .count(),
        2
    );

    let cfg = format!("{CFG}\n[[pin]]\npath = \"../app.gone\"\ncompose_project = \"app-gone\"\n");
    let mut s = clean();
    s.config = config::parse(&cfg, &Path::new(BASE).join("app")).unwrap();
    s.containers
        .push(container("g-1", "app-gone", None, false, &[]));
    let c = codes(&s);
    assert!(c.contains(&Code::OrphanSuspected));
    assert!(c.contains(&Code::WorktreeStale));
}

#[test]
fn docker_published_listener_is_one_resource_owned_by_container() {
    let mut s = clean();
    s.containers.push(container(
        "app-pay-web-1",
        "app-pay",
        Some(live("/w/app.pay")),
        true,
        &[3001],
    ));
    let mut l = listener(
        3001,
        Some(proc_in(
            77,
            live("/Users/dev/Library/Containers/com.docker.docker/Data"),
        )),
        Holders::NotChecked,
    );
    l.addr = None;
    s.listeners.push(l);
    let e = evaluate(&s);
    let f = e
        .findings
        .iter()
        .find(|f| f.code == Code::PortWrongOwner)
        .expect("compose-confirmed owner");
    assert_eq!(f.confidence, Confidence::Confirmed);
    assert!(
        f.evidence
            .iter()
            .any(|ev| matches!(ev, Evidence::Compose { .. }))
    );
}

#[test]
fn worktree_state_findings() {
    let mut locked = wt("app.locked");
    locked.locked = Some("usb".into());
    locked.disk = DiskState::Missing;
    let mut gone = wt("app.gone");
    gone.prunable = Some("gitdir missing".into());
    gone.disk = DiskState::Missing;
    let s = snap(
        CFG,
        vec![wt("app"), locked, gone],
        vec![(
            "app",
            env(Some(port(3000)), Some(db(1, "a")), Some(project("a"))),
        )],
    );
    let c = codes(&s);
    assert!(c.contains(&Code::WorktreeLocked));
    assert!(c.contains(&Code::WorktreeStale));
}

#[test]
fn env_file_shared_by_identity() {
    let mut s = clean();
    let id = FileId { dev: 9, ino: 9 };
    for w in ["app.auth", "app.pay"] {
        s.env.get_mut(&WorktreeId(w.into())).unwrap().files[0].state = EnvFileState::Read { id };
    }
    let e = evaluate(&s);
    let f = e
        .findings
        .iter()
        .find(|f| f.code == Code::EnvFileShared)
        .unwrap();
    assert_eq!(f.worktree_ids.len(), 2);

    let mut s = clean();
    s.env.get_mut(&WorktreeId("app.auth".into())).unwrap().files[0].state = EnvFileState::Outside {
        id: Some(FileId { dev: 1, ino: 1 }),
    };
    assert!(has(&s, Code::EnvFileShared));
}

#[test]
fn unverified_values_idle_versus_active() {
    let mut s = clean();
    s.env
        .get_mut(&WorktreeId("app.auth".into()))
        .unwrap()
        .ports
        .insert("web".into(), Observed::Missing);
    let e = evaluate(&s);
    assert!(
        e.findings
            .iter()
            .any(|f| f.code == Code::ConfigValueUnverified)
    );
    assert!(!e.unverified_active);
    assert_eq!(report::build(&s, false, 0).status, report::Status::Pass);
    assert_eq!(report::build(&s, true, 0).status, report::Status::Fail);

    // Active worktree (running container) with unverified values → incomplete.
    s.containers.push(container(
        "app-auth-web-1",
        "app-auth",
        Some(live("/w/app.auth")),
        true,
        &[],
    ));
    assert!(evaluate(&s).unverified_active);
    assert_eq!(
        report::build(&s, false, 0).status,
        report::Status::Incomplete
    );
}

#[test]
fn no_env_files_is_one_finding() {
    let mut s = clean();
    let e = s.env.get_mut(&WorktreeId("app.pay".into())).unwrap();
    *e = WorktreeEnv {
        files: vec![EnvFileObs {
            file: ".env".into(),
            state: EnvFileState::Absent,
        }],
        ..Default::default()
    };
    e.ports.insert("web".into(), Observed::Missing);
    e.database = Some(Observed::Missing);
    e.compose_project = Some(Observed::Missing);
    let n = evaluate(&s)
        .findings
        .iter()
        .filter(|f| f.code == Code::ConfigValueUnverified)
        .count();
    assert_eq!(n, 1);
}

#[test]
fn excluded_worktrees_make_no_claims_but_still_own_resources() {
    let mut s = clean();
    s.worktrees[2].excluded = Some("app.*".into());
    s.env.remove(&WorktreeId("app.pay".into()));
    s.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.pay"))),
        Holders::Confirmed(vec![proc_in(5, live("/w/app.pay"))]),
    ));
    let e = evaluate(&s);
    assert!(e.findings.iter().any(|f| f.code == Code::PortWrongOwner));
    assert!(e.resolution.get(&WorktreeId("app.pay".into())).is_none());
}

#[test]
fn collector_gaps_and_status_matrix() {
    let mut s = clean();
    s.coverage.docker =
        CollectorStatus::new(CoverageState::Unavailable, true).note("engine not reachable");
    let r = report::build(&s, false, 0);
    assert!(
        r.findings
            .iter()
            .any(|f| f.code == Code::CollectorUnavailable)
    );
    assert_eq!(r.status, report::Status::Incomplete);
    assert_eq!(r.exit_code(), 3);
    // Optional collector failure is not a gap.
    s.coverage.docker.required = false;
    let r = report::build(&s, false, 0);
    assert_eq!(r.status, report::Status::Pass);
    // Errors on a complete scan → exit 1.
    s.env
        .get_mut(&WorktreeId("app.auth".into()))
        .unwrap()
        .database = Some(db(5434, "pay"));
    assert_eq!(report::build(&s, false, 0).exit_code(), 1);
}

#[test]
fn determinism_under_permutation() {
    let mut a = clean();
    a.listeners.push(listener(
        3001,
        Some(proc_in(5, live("/w/app.pay"))),
        Holders::NotChecked,
    ));
    a.listeners.push(listener(
        3002,
        Some(proc_in(6, live("/w/app.auth"))),
        Holders::NotChecked,
    ));
    a.containers.push(container(
        "c1",
        "app-auth",
        Some(live("/w/app.pay")),
        true,
        &[],
    ));
    a.containers.push(container(
        "c2",
        "zzz",
        Some(PathObs::Deleted("/w/app.old".into())),
        true,
        &[],
    ));
    let mut b = a.clone();
    b.listeners.reverse();
    b.containers.reverse();
    b.worktrees.reverse();
    let ra = serde_json::to_string(&report::build(&a, false, 0)).unwrap();
    let rb = serde_json::to_string(&report::build(&b, false, 0)).unwrap();
    // Worktree rows follow input order by design; compare findings/resources.
    let fa = serde_json::to_string(&report::build(&a, false, 0).findings).unwrap();
    let fb = serde_json::to_string(&report::build(&b, false, 0).findings).unwrap();
    assert_eq!(fa, fb);
    assert!(!ra.is_empty() && !rb.is_empty());
}

#[test]
fn every_code_is_exercised_somewhere() {
    // Guard: keep this list in sync with the scenario tests above.
    let covered = [
        Code::PortDuplicate,
        Code::PortConfigMismatch,
        Code::PortWrongOwner,
        Code::DbDuplicate,
        Code::DbCrossWorktree,
        Code::DbTargetMismatch,
        Code::ComposeDuplicate,
        Code::ComposeProjectMismatch,
        Code::WorktreeStale,
        Code::PortOwnerUnknown,
        Code::PortOwnerSuspected,
        Code::ComposeOwnerUnknown,
        Code::ComposeOwnerSuspected,
        Code::OrphanContainer,
        Code::OrphanSuspected,
        Code::OrphanProcess,
        Code::EnvFileShared,
        Code::ConfigValueUnverified,
        Code::CollectorUnavailable,
        Code::PortIdle,
        Code::WorktreeLocked,
        Code::SharedResource,
    ];
    for c in Code::ALL {
        assert!(covered.contains(c), "{c} has no scenario test");
    }
}

/// Engine port forwarders, from real captures (tests/fixtures/engines): the
/// container list and listener rows observed with the same Compose stack on
/// each engine. The forwarder's cwd is wherever the engine was started, which
/// for OrbStack and Colima is commonly a worktree.
mod engines {
    use super::*;
    use crate::collectors::{docker, netstat};
    use crate::rules::attribution::{self, OTHER_ENGINE_FORWARDER, UNJOINED_FORWARDER};

    const ENGINES: [(&str, &str, &str); 4] = [
        (
            "desktop",
            include_str!("../../tests/fixtures/engines/desktop.containers.json"),
            include_str!("../../tests/fixtures/engines/desktop.netstat.txt"),
        ),
        (
            "orbstack",
            include_str!("../../tests/fixtures/engines/orbstack.containers.json"),
            include_str!("../../tests/fixtures/engines/orbstack.netstat.txt"),
        ),
        (
            "colima-ssh",
            include_str!("../../tests/fixtures/engines/colima-ssh.containers.json"),
            include_str!("../../tests/fixtures/engines/colima-ssh.netstat.txt"),
        ),
        (
            "colima-grpc",
            include_str!("../../tests/fixtures/engines/colima-grpc.containers.json"),
            include_str!("../../tests/fixtures/engines/colima-grpc.netstat.txt"),
        ),
    ];
    /// The fixture stack publishes 127.0.0.1:47931 and 0.0.0.0/[::]:47932.
    const PUBLISHED: u16 = 47932;

    /// `clean()` with app.pay claiming the published port, the engine's
    /// listeners bound by a forwarder whose cwd is `cwd`, and (optionally)
    /// the captured containers, whose Compose working directory is app.pay.
    fn scenario(
        containers: &str,
        rows: &str,
        cwd: PathObs,
        with_containers: bool,
        proxy: Option<bool>,
    ) -> Snapshot {
        let mut s = clean();
        s.env
            .get_mut(&WorktreeId("app.pay".into()))
            .unwrap()
            .ports
            .insert("web".into(), port(PUBLISHED));
        let parsed = netstat::parse(rows);
        assert_eq!(parsed.anomalies, 0);
        let pid = parsed.listeners[0].pid.expect("pid column");
        assert!(parsed.listeners.iter().all(|l| l.pid == Some(pid)));
        s.listeners = parsed
            .listeners
            .iter()
            .map(|l| Listener {
                family: l.family,
                addr: l.addr,
                port: l.port,
                binder: Some(proc_in(pid, cwd.clone())),
                holders: Holders::NotChecked,
            })
            .collect();
        if with_containers {
            s.containers = docker::parse_containers(containers.as_bytes(), &|p| {
                assert_eq!(p, Path::new("/Users/dev/src/app"));
                live("/w/app.pay")
            })
            .unwrap();
        }
        s.engine_proxies = proxy
            .map(|inspected| EngineProxy { pid, inspected })
            .into_iter()
            .collect();
        s
    }

    fn non_info(s: &Snapshot) -> Vec<Code> {
        evaluate(s)
            .findings
            .into_iter()
            .filter(|f| f.severity != Severity::Info)
            .map(|f| f.code)
            .collect()
    }

    #[test]
    fn published_ports_join_the_container_whatever_the_forwarder_cwd() {
        for (engine, containers, rows) in ENGINES {
            let s = scenario(containers, rows, live("/w/app.auth"), true, Some(true));
            let e = evaluate(&s);
            assert!(
                e.findings.iter().all(|f| f.severity == Severity::Info),
                "{engine}: {:#?}",
                e.findings
            );
            let attr = attribution::attribute(&s, &e.resolution);
            for (i, l) in s.listeners.iter().enumerate() {
                assert!(attr.joined[i].is_some(), "{engine}: {l:?} not joined");
                assert_eq!(
                    attr.listeners[i].worktree().map(|w| w.0.as_str()),
                    Some("app.pay"),
                    "{engine}"
                );
            }
            assert!(e.active.contains(&WorktreeId("app.pay".into())));
            assert!(
                !e.active.contains(&WorktreeId("app.auth".into())),
                "{engine}: forwarder cwd made app.auth active"
            );
        }
    }

    #[test]
    fn unjoined_forwarder_is_unknown_never_a_worktree() {
        for (engine, containers, rows) in ENGINES {
            // Control: without engine identity the cwd is (wrongly) evidence.
            let blind = scenario(containers, rows, live("/w/app.auth"), false, None);
            assert!(
                non_info(&blind).contains(&Code::PortOwnerSuspected),
                "{engine}"
            );

            let s = scenario(containers, rows, live("/w/app.auth"), false, Some(true));
            let codes = non_info(&s);
            assert!(
                !codes.is_empty() && codes.iter().all(|c| *c == Code::PortOwnerUnknown),
                "{engine}: {codes:?}"
            );
            let e = evaluate(&s);
            let f = e
                .findings
                .iter()
                .find(|f| f.code == Code::PortOwnerUnknown)
                .unwrap();
            assert_eq!(
                f.observed,
                Some(Val::Text {
                    text: UNJOINED_FORWARDER.into()
                }),
                "{engine}"
            );
            assert!(e.active.is_empty() || !e.active.contains(&WorktreeId("app.auth".into())));
            let res = crate::rules::resolve::resolve(&s);
            assert!(
                attribution::confirmation_ports(&s, &res).is_empty(),
                "{engine}: forwarder sent to lsof"
            );
            assert_eq!(
                attribution::confirmation_ports(&blind, &res),
                vec![PUBLISHED],
                "{engine}"
            );

            let other = scenario(containers, rows, live("/w/app.auth"), false, Some(false));
            let e = evaluate(&other);
            let f = e
                .findings
                .iter()
                .find(|f| f.code == Code::PortOwnerUnknown)
                .unwrap();
            assert_eq!(
                f.observed,
                Some(Val::Text {
                    text: OTHER_ENGINE_FORWARDER.into()
                }),
                "{engine}"
            );
        }
    }

    #[test]
    fn forwarder_started_in_a_removed_worktree_is_not_a_leftover() {
        for (engine, containers, rows) in ENGINES {
            let gone = PathObs::Deleted(PathBuf::from("/w/app.gone"));
            let blind = scenario(containers, rows, gone.clone(), false, None);
            assert!(has(&blind, Code::OrphanProcess), "{engine}: control");
            let s = scenario(containers, rows, gone, false, Some(true));
            assert!(!has(&s, Code::OrphanProcess), "{engine}");
        }
    }

    #[test]
    fn confirmed_holder_that_is_a_forwarder_is_unknown() {
        let (_, containers, rows) = ENGINES[1];
        let mut s = scenario(containers, rows, live("/w/app.auth"), false, Some(true));
        let pid = s.engine_proxies[0].pid;
        for l in &mut s.listeners {
            l.binder = None;
            l.holders = Holders::Confirmed(vec![proc_in(pid, live("/w/app.auth"))]);
        }
        let codes = non_info(&s);
        assert!(
            !codes.is_empty() && codes.iter().all(|c| *c == Code::PortOwnerUnknown),
            "{codes:?}"
        );
    }
}
