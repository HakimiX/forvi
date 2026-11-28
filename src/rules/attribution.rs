//! Ownership attribution (architecture §8.2–§8.3). Conservative by design:
//! deleted, denied, exited or reused observations never establish ownership.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::model::{
    Container, EngineProxy, Holders, Listener, PathObs, Proc, ProcStatus, Published, Worktree,
    WorktreeId,
};
use crate::snapshot::Snapshot;

use super::resolve::Resolution;

/// Why a deleted path is associated with this repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Association {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Worktree { id: WorktreeId, strong: bool },
    Ambiguous(Vec<WorktreeId>),
    Orphan(Association),
    Unknown(&'static str),
}

impl Owner {
    pub fn worktree(&self) -> Option<&WorktreeId> {
        match self {
            Self::Worktree { id, .. } => Some(id),
            _ => None,
        }
    }
}

pub struct Roots<'a> {
    live: HashMap<&'a Path, &'a WorktreeId>,
    gone: Vec<(&'a Path, String)>,
    stale_pins: Vec<&'a Path>,
    config: &'a Config,
}

impl<'a> Roots<'a> {
    pub fn new(worktrees: &'a [Worktree], config: &'a Config) -> Self {
        let mut live = HashMap::new();
        let mut gone = Vec::new();
        for w in worktrees {
            if w.is_live() {
                live.insert(w.path.as_path(), &w.id);
            } else if w.prunable.is_some() {
                gone.push((w.path.as_path(), format!("prunable worktree {}", w.id)));
            } else {
                gone.push((w.path.as_path(), format!("missing worktree {}", w.id)));
            }
        }
        let stale_pins = config
            .pins
            .iter()
            .filter(|p| !worktrees.iter().any(|w| w.path == p.path))
            .map(|p| p.path.as_path())
            .collect();
        Self {
            live,
            gone,
            stale_pins,
            config,
        }
    }

    /// Deepest live worktree containing an existing canonical path.
    pub fn owner_of_live(&self, path: &Path) -> Option<&'a WorktreeId> {
        path.ancestors().find_map(|a| self.live.get(a).copied())
    }

    /// Repository association of a deleted path, strongest evidence first.
    /// Never returns ownership: a deleted path is never given to a live
    /// ancestor worktree (review H2).
    pub fn association(&self, deleted: &Path) -> Option<Association> {
        let assoc = |reason: String| {
            Some(Association {
                path: deleted.to_path_buf(),
                reason,
            })
        };
        if let Some(pin) = self.stale_pins.iter().find(|p| deleted.starts_with(p)) {
            return assoc(format!("under stale pin {}", pin.display()));
        }
        if let Some((_, why)) = self.gone.iter().find(|(p, _)| deleted.starts_with(p)) {
            return assoc(format!("under {why}"));
        }
        if let Some(id) = self.owner_of_live(deleted) {
            return assoc(format!("was inside worktree {id}"));
        }
        if let Some(g) = self
            .config
            .worktree_roots
            .iter()
            .find(|g| g.matches_ancestor(deleted))
        {
            return assoc(format!("matches worktree_roots `{}`", g.raw));
        }
        None
    }
}

enum PathOwner<'a> {
    Live(&'a WorktreeId),
    Outside,
    Orphan(Association),
    Unknown,
}

fn classify<'a>(roots: &Roots<'a>, obs: Option<&PathObs>) -> PathOwner<'a> {
    match obs {
        Some(PathObs::Live(p)) => roots
            .owner_of_live(p)
            .map_or(PathOwner::Outside, PathOwner::Live),
        Some(PathObs::Deleted(p)) => roots
            .association(p)
            .map_or(PathOwner::Outside, PathOwner::Orphan),
        Some(PathObs::Inaccessible(_)) | None => PathOwner::Unknown,
    }
}

fn procs_owner(roots: &Roots<'_>, procs: &[&Proc], confirmed: bool) -> Owner {
    if procs.is_empty() {
        return Owner::Unknown(if confirmed {
            "no listening process of the current user holds the socket"
        } else {
            "the process that bound the socket is not available"
        });
    }
    let mut ids = BTreeSet::new();
    let mut all_mapped = true;
    for p in procs {
        if p.status != ProcStatus::Alive {
            all_mapped = false;
            continue;
        }
        match classify(roots, p.cwd.as_ref()) {
            PathOwner::Orphan(a) => return Owner::Orphan(a),
            PathOwner::Live(id) => {
                ids.insert(id.clone());
            }
            PathOwner::Outside | PathOwner::Unknown => all_mapped = false,
        }
    }
    match ids.len() {
        0 => {
            Owner::Unknown("the process working directory is outside every worktree or unreadable")
        }
        1 => Owner::Worktree {
            id: ids.into_iter().next().expect("one id"),
            strong: confirmed && all_mapped,
        },
        _ => Owner::Ambiguous(ids.into_iter().collect()),
    }
}

pub fn compatible(listener: Option<std::net::IpAddr>, published: Option<std::net::IpAddr>) -> bool {
    listener == published
}

/// Ownership of every listener and container in a snapshot.
pub struct Attribution {
    /// Parallel to `snapshot.listeners`.
    pub listeners: Vec<Owner>,
    /// Parallel to `snapshot.listeners`: index of the joined container.
    pub joined: Vec<Option<usize>>,
    /// Parallel to `snapshot.containers`.
    pub containers: Vec<Owner>,
}

impl Attribution {
    pub fn is_active(&self, snap: &Snapshot, id: &WorktreeId) -> bool {
        self.listeners.iter().any(|o| o.worktree() == Some(id))
            || self
                .containers
                .iter()
                .zip(&snap.containers)
                .any(|(o, c)| c.running && o.worktree() == Some(id))
    }
}

pub fn container_owner(roots: &Roots<'_>, res: &Resolution, c: &Container) -> Owner {
    let Some(compose) = &c.compose else {
        return Owner::Unknown("container is not managed by Compose");
    };
    match &compose.working_dir {
        Some(obs) => match classify(roots, Some(obs)) {
            PathOwner::Live(id) => Owner::Worktree {
                id: id.clone(),
                strong: true,
            },
            PathOwner::Orphan(a) => Owner::Orphan(a),
            PathOwner::Outside => {
                Owner::Unknown("Compose working directory is outside every worktree")
            }
            PathOwner::Unknown => Owner::Unknown("Compose working directory is not accessible"),
        },
        None => {
            let claimants = res.project_claimants(&compose.project);
            match claimants.len() {
                0 => Owner::Unknown("Compose project is not claimed by any worktree"),
                1 => Owner::Worktree {
                    id: claimants[0].clone(),
                    strong: false,
                },
                _ => Owner::Ambiguous(claimants),
            }
        }
    }
}

pub fn attribute(snap: &Snapshot, res: &Resolution) -> Attribution {
    let roots = Roots::new(&snap.worktrees, &snap.config);
    let containers: Vec<Owner> = snap
        .containers
        .iter()
        .map(|c| container_owner(&roots, res, c))
        .collect();
    let mut published: HashMap<u16, Vec<(usize, &Published)>> = HashMap::new();
    for (i, c) in snap
        .containers
        .iter()
        .enumerate()
        .filter(|(_, c)| c.running)
    {
        for p in &c.published {
            published.entry(p.port).or_default().push((i, p));
        }
    }
    let mut owners = Vec::with_capacity(snap.listeners.len());
    let mut joined = Vec::with_capacity(snap.listeners.len());
    for l in &snap.listeners {
        let join = published
            .get(&l.port)
            .and_then(|v| v.iter().find(|(_, p)| compatible(l.addr, p.addr)))
            .map(|(i, _)| *i);
        joined.push(join);
        owners.push(match join {
            Some(i) => containers[i].clone(),
            None => listener_owner(&roots, &snap.engine_proxies, l),
        });
    }
    Attribution {
        listeners: owners,
        joined,
        containers,
    }
}

/// Reason given for a listener held by a Docker engine's port forwarder that
/// no running container of the inspected engine publishes.
pub const UNJOINED_FORWARDER: &str = "held by the Docker engine's port forwarder, but no running container publishes this address (host networking, an engine-internal service, or a forward that is closing)";
/// Reason given for a listener held by another local engine's forwarder.
pub const OTHER_ENGINE_FORWARDER: &str =
    "held by the port forwarder of another local Docker engine, whose containers are not inspected";

/// The engine proxy among a listener's binder and confirmed holders, if any.
pub fn engine_proxy<'a>(proxies: &'a [EngineProxy], l: &Listener) -> Option<&'a EngineProxy> {
    let holders: &[Proc] = match &l.holders {
        Holders::Confirmed(procs) => procs,
        Holders::NotChecked | Holders::CheckFailed(_) => &[],
    };
    let mut pids = l.binder.iter().chain(holders).map(|p| p.pid);
    pids.find_map(|pid| proxies.iter().find(|e| e.pid == pid))
}

/// Ownership of a listener not joined to a container. An engine's port
/// forwarder never establishes ownership: its working directory is wherever
/// the engine was started (architecture D15).
pub fn listener_owner(roots: &Roots<'_>, proxies: &[EngineProxy], l: &Listener) -> Owner {
    if let Some(e) = engine_proxy(proxies, l) {
        return Owner::Unknown(if e.inspected {
            UNJOINED_FORWARDER
        } else {
            OTHER_ENGINE_FORWARDER
        });
    }
    match &l.holders {
        Holders::Confirmed(procs) => {
            let refs: Vec<&Proc> = procs.iter().collect();
            procs_owner(roots, &refs, true)
        }
        Holders::NotChecked | Holders::CheckFailed(_) => match &l.binder {
            Some(b) if b.status == ProcStatus::Alive => procs_owner(roots, &[b], false),
            Some(b) if b.status == ProcStatus::Denied => {
                Owner::Unknown("the socket belongs to another user's process")
            }
            Some(_) => {
                Owner::Unknown("the process that bound the socket has exited or its PID was reused")
            }
            None => Owner::Unknown("netstat did not report a process for the socket"),
        },
    }
}

/// Claimed, non-shared, single-claimant ports whose ownership needs holder
/// confirmation before Forvi may accuse a worktree (architecture §7.5).
/// Container-published ports and engine forwarders are never confirmed.
pub fn confirmation_ports(snap: &Snapshot, res: &Resolution) -> Vec<u16> {
    let roots = Roots::new(&snap.worktrees, &snap.config);
    let mut claimants: HashMap<u16, BTreeSet<&WorktreeId>> = HashMap::new();
    for (_, c) in &res.claims {
        for p in &c.ports {
            claimants.entry(p.port).or_default().insert(&p.worktree);
        }
    }
    let docker_ports: BTreeSet<u16> = snap
        .containers
        .iter()
        .filter(|c| c.running)
        .flat_map(|c| c.published.iter().map(|p| p.port))
        .collect();
    let mut out = BTreeSet::new();
    for l in &snap.listeners {
        if snap.config.shared_ports.contains(&l.port)
            || docker_ports.contains(&l.port)
            || engine_proxy(&snap.engine_proxies, l).is_some()
        {
            continue;
        }
        let Some(ids) = claimants.get(&l.port) else {
            continue;
        };
        if ids.len() != 1 {
            continue;
        }
        let claimant = ids.iter().next().copied();
        let needs = match &l.binder {
            None => false,
            Some(b) => match b.status {
                ProcStatus::Denied => false,
                ProcStatus::Exited | ProcStatus::Reused | ProcStatus::Unknown => true,
                ProcStatus::Alive => match procs_owner(&roots, &[b], false) {
                    Owner::Worktree { id, .. } => Some(&id) != claimant,
                    Owner::Orphan(_) => false,
                    _ => true,
                },
            },
        };
        if needs {
            out.insert(l.port);
        }
    }
    out.into_iter().take(32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DiskState;

    fn wt(id: &str, path: &str) -> Worktree {
        Worktree {
            id: WorktreeId(id.into()),
            path: path.into(),
            primary: false,
            head: None,
            branch: None,
            detached: false,
            locked: None,
            prunable: None,
            disk: DiskState::Present,
            excluded: None,
        }
    }

    fn cfg() -> Config {
        crate::config::parse(
            "version = 1\nworktree_roots = [\"/w/app.*\"]",
            Path::new("/w/app"),
        )
        .unwrap()
    }

    #[test]
    fn deepest_root_wins() {
        let wts = vec![
            wt("app", "/w/app"),
            wt("agent", "/w/app/.claude/worktrees/a"),
        ];
        let c = cfg();
        let r = Roots::new(&wts, &c);
        assert_eq!(r.owner_of_live(Path::new("/w/app/src")).unwrap().0, "app");
        assert_eq!(
            r.owner_of_live(Path::new("/w/app/.claude/worktrees/a/web"))
                .unwrap()
                .0,
            "agent"
        );
        assert_eq!(r.owner_of_live(Path::new("/elsewhere")), None);
    }

    #[test]
    fn x3_deleted_nested_worktree_is_never_owned_by_primary() {
        let wts = vec![wt("app", "/w/app")];
        let c = cfg();
        let r = Roots::new(&wts, &c);
        let proc = Proc {
            pid: 7,
            name: None,
            status: ProcStatus::Alive,
            cwd: Some(PathObs::Deleted("/w/app/.claude/worktrees/agent-1".into())),
        };
        match procs_owner(&r, &[&proc], true) {
            Owner::Orphan(a) => assert!(a.reason.contains("app")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn association_order_and_unrelated_paths() {
        let mut gone = wt("app.old", "/w/app.old");
        gone.prunable = Some("gone".into());
        let wts = vec![wt("app", "/w/app"), gone];
        let c = cfg();
        let r = Roots::new(&wts, &c);
        assert!(
            r.association(Path::new("/w/app.old/x"))
                .unwrap()
                .reason
                .contains("prunable")
        );
        assert!(
            r.association(Path::new("/w/app.removed"))
                .unwrap()
                .reason
                .contains("worktree_roots")
        );
        assert_eq!(r.association(Path::new("/tmp/unrelated")), None);
    }

    #[test]
    fn x5_dead_binder_and_reused_pid_are_never_owned() {
        let wts = vec![wt("app", "/w/app")];
        let c = cfg();
        let r = Roots::new(&wts, &c);
        for status in [ProcStatus::Exited, ProcStatus::Reused, ProcStatus::Denied] {
            let l = Listener {
                family: crate::model::Family::Tcp4,
                addr: None,
                port: 3000,
                binder: Some(Proc {
                    pid: 9,
                    name: None,
                    status,
                    cwd: Some(PathObs::Live("/w/app".into())),
                }),
                holders: Holders::NotChecked,
            };
            assert!(
                matches!(listener_owner(&r, &[], &l), Owner::Unknown(_)),
                "{status:?}"
            );
        }
    }

    #[test]
    fn strong_only_when_all_confirmed_holders_agree() {
        let wts = vec![wt("a", "/w/a"), wt("b", "/w/b")];
        let c = cfg();
        let r = Roots::new(&wts, &c);
        let p = |cwd: &str| Proc {
            pid: 1,
            name: None,
            status: ProcStatus::Alive,
            cwd: Some(PathObs::Live(cwd.into())),
        };
        let (pa, pa2, pb, out) = (p("/w/a"), p("/w/a/x"), p("/w/b"), p("/"));
        assert_eq!(
            procs_owner(&r, &[&pa, &pa2], true),
            Owner::Worktree {
                id: WorktreeId("a".into()),
                strong: true
            }
        );
        assert_eq!(
            procs_owner(&r, &[&pa], false),
            Owner::Worktree {
                id: WorktreeId("a".into()),
                strong: false
            }
        );
        assert_eq!(
            procs_owner(&r, &[&pa, &out], true),
            Owner::Worktree {
                id: WorktreeId("a".into()),
                strong: false
            }
        );
        assert!(matches!(
            procs_owner(&r, &[&pa, &pb], true),
            Owner::Ambiguous(_)
        ));
        assert!(matches!(procs_owner(&r, &[], true), Owner::Unknown(_)));
    }
}
