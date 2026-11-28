//! One scan: bounded collection, holder confirmation, then pure rules.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::bounded;
use crate::collectors::{docker, env, git, lsof, netstat, nettop};
use crate::config::{self, Config, ConfigError};
use crate::exec::{self, Cmd, ExecError, LSOF, NETSTAT, NETTOP};
use crate::model::{
    CollectorStatus, Container, Coverage, CoverageState, DiskState, ErrKind, Holders, Listener,
    PathObs, Proc, ProcStatus, Worktree, WorktreeEnv, WorktreeId,
};
use crate::paths::display_id;
use crate::probe::{Probe, ProcFacts, SocketError};
use crate::report::{self, Report};
use crate::rules;
use crate::snapshot::Snapshot;
use crate::sys::ProcError;

#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// Directory inside the repository (default: current directory).
    pub repo: Option<PathBuf>,
    /// Explicit configuration file.
    pub config: Option<PathBuf>,
    pub deadline: Duration,
    pub strict: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            repo: None,
            config: None,
            deadline: Duration::from_secs(5),
            strict: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FatalError {
    #[error("git was not found on a trusted PATH entry")]
    GitNotFound,
    #[error("{0} is not inside a Git repository")]
    NotARepository(PathBuf),
    #[error("Git refused the repository because of its ownership")]
    DubiousOwnership,
    #[error("Git 2.36 or newer is required")]
    GitTooOld,
    #[error("git worktree list failed: {0}")]
    Git(String),
    #[error("the primary worktree is bare; pass --config PATH")]
    BareNeedsConfig,
    #[error("{0}")]
    Config(#[from] ConfigError),
    #[error("timed out reading the repository and configuration")]
    Timeout,
    #[error("cannot determine the current directory")]
    NoCurrentDir,
}

impl FatalError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::GitNotFound => "git_not_found",
            Self::NotARepository(_) => "not_a_repository",
            Self::DubiousOwnership => "dubious_ownership",
            Self::GitTooOld => "git_too_old",
            Self::Git(_) => "git_failed",
            Self::BareNeedsConfig => "bare_needs_config",
            Self::Config(ConfigError::NotFound(_)) => "config_not_found",
            Self::Config(ConfigError::Read { .. }) => "config_unreadable",
            Self::Config(ConfigError::Invalid { .. }) => "config_invalid",
            Self::Timeout => "timeout",
            Self::NoCurrentDir => "no_current_dir",
        }
    }

    /// Actionable next step for the user.
    pub fn guidance(&self) -> Option<String> {
        match self {
            Self::Config(ConfigError::NotFound(p)) => Some(format!(
                "Forvi needs a configuration before it can verify anything. Run `forvi init` in the primary worktree (expected at {}).",
                p.display()
            )),
            Self::DubiousOwnership => Some("add the repository to Git's safe.directory, or run Forvi as the repository owner".into()),
            Self::BareNeedsConfig => Some("bare repositories have no primary worktree; pass --config with the configuration path".into()),
            Self::GitNotFound => Some("install Git 2.36+ in a directory on PATH outside the repository".into()),
            _ => None,
        }
    }
}

struct Inventory {
    worktrees: Vec<Worktree>,
    config: Config,
}

/// Run one complete scan.
pub fn scan(opts: &ScanOptions, probe: Arc<dyn Probe>) -> Result<Report, FatalError> {
    let deadline = Instant::now() + opts.deadline;
    let start_dir = match &opts.repo {
        Some(r) => r.clone(),
        None => std::env::current_dir().map_err(|_| FatalError::NoCurrentDir)?,
    };

    let inv_probe = Arc::clone(&probe);
    let inv_opts = opts.clone();
    let inv = bounded::run(deadline, move || {
        inventory(&*inv_probe, &inv_opts, &start_dir, deadline)
    })
    .ok_or(FatalError::Timeout)??;
    let Inventory { worktrees, config } = inv;

    // Collectors. netstat runs before the container list (review L6).
    let (netstat_done_tx, netstat_done_rx) = mpsc::channel::<()>();
    let ports_required = !config.ports.is_empty();
    let ports = {
        let probe = Arc::clone(&probe);
        bounded::spawn(move || collect_ports(&*probe, deadline, ports_required, netstat_done_tx))
    };
    let envs = {
        let worktrees = worktrees.clone();
        let config = config.clone();
        bounded::spawn(move || collect_env(&worktrees, &config))
    };
    let docker_required = config.compose_enabled();
    let docker = {
        let probe = Arc::clone(&probe);
        let mut forbidden: Vec<PathBuf> = worktrees.iter().map(|w| w.path.clone()).collect();
        forbidden.push(config.dir.clone());
        bounded::spawn(move || {
            collect_docker(
                &*probe,
                &forbidden,
                deadline,
                docker_required,
                netstat_done_rx,
            )
        })
    };

    let (listeners, ports_status) = ports.wait(deadline).unwrap_or_else(|| {
        (
            Vec::new(),
            CollectorStatus::new(CoverageState::Unavailable, ports_required).note("timed out"),
        )
    });
    let env_required = config.declares_env_keys();
    let env = envs.wait(deadline);
    let env_status = if env.is_some() {
        CollectorStatus::new(CoverageState::Complete, env_required)
    } else {
        CollectorStatus::new(CoverageState::Unavailable, env_required)
            .note("timed out reading env files")
    };
    let (containers, docker_status) = docker.wait(deadline).unwrap_or_else(|| {
        (
            Vec::new(),
            CollectorStatus::new(CoverageState::Unavailable, docker_required).note("timed out"),
        )
    });

    let mut snapshot = Snapshot {
        config,
        worktrees,
        env: env.unwrap_or_default(),
        listeners,
        containers,
        coverage: Coverage {
            git: CollectorStatus::new(CoverageState::Complete, true),
            config: CollectorStatus::new(CoverageState::Complete, true),
            env: env_status,
            ports: ports_status,
            docker: docker_status,
        },
    };

    // Confirm holders before any accusation (architecture D11).
    if snapshot.coverage.ports.state != CoverageState::Unavailable {
        let resolution = rules::resolve::resolve(&snapshot);
        let suspect = rules::attribution::confirmation_ports(&snapshot, &resolution);
        if !suspect.is_empty() {
            let probe = Arc::clone(&probe);
            let ports = suspect.clone();
            let result = bounded::run(deadline, move || confirm(&*probe, &ports, deadline))
                .unwrap_or(Err(ErrKind::Timeout));
            apply_confirmation(&mut snapshot.listeners, &suspect, result);
        }
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(report::build(&snapshot, opts.strict, now))
}

/// The primary worktree of the repository containing `start`, or `None`
/// when the repository is bare.
pub fn primary_worktree(start: &Path) -> Result<Option<PathBuf>, FatalError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let records = git_records(&crate::probe::SystemProbe, start, &[], deadline)?;
    let first = records
        .first()
        .ok_or_else(|| FatalError::Git("empty worktree list".into()))?;
    Ok((!first.bare).then(|| canonical_or(&first.path)))
}

fn git_records(
    probe: &dyn Probe,
    start: &Path,
    extra_forbidden: &[PathBuf],
    deadline: Instant,
) -> Result<Vec<git::GitRecord>, FatalError> {
    let mut forbidden: Vec<PathBuf> = exec::enclosing_worktree(start).into_iter().collect();
    forbidden.extend_from_slice(extra_forbidden);
    let git_exe = exec::resolve("git", std::env::var_os("PATH").as_deref(), &forbidden)
        .ok_or(FatalError::GitNotFound)?;
    let cmd = Cmd::new(git_exe)
        .arg("-C")
        .arg(start)
        .args([
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])
        .stderr();
    let out = probe.run(&cmd, deadline).map_err(|e| match e {
        ExecError::Timeout => FatalError::Timeout,
        ExecError::NotFound => FatalError::GitNotFound,
        other => FatalError::Git(other.to_string()),
    })?;
    if out.status != Some(0) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(if stderr.contains("not a git repository") {
            FatalError::NotARepository(start.to_path_buf())
        } else if stderr.contains("dubious ownership") {
            FatalError::DubiousOwnership
        } else if stderr.contains("unknown option") || stderr.contains("usage: git worktree") {
            FatalError::GitTooOld
        } else {
            FatalError::Git(crate::output::sanitize::line(&stderr, 200))
        });
    }
    git::parse(&out.stdout).map_err(|e| FatalError::Git(e.to_string()))
}

fn inventory(
    probe: &dyn Probe,
    opts: &ScanOptions,
    start: &Path,
    deadline: Instant,
) -> Result<Inventory, FatalError> {
    let config_dir: Vec<PathBuf> = opts
        .config
        .as_ref()
        .and_then(|c| c.parent())
        .and_then(|d| std::fs::canonicalize(d).ok())
        .into_iter()
        .collect();
    let records = git_records(probe, start, &config_dir, deadline)?;
    let primary_record = records
        .first()
        .ok_or_else(|| FatalError::Git("empty worktree list".into()))?;
    let primary_path = (!primary_record.bare).then(|| canonical_or(&primary_record.path));

    let config_path = match (&opts.config, &primary_path) {
        (Some(c), _) => c.clone(),
        (None, Some(p)) => p.join(config::FILE_NAME),
        (None, None) => return Err(FatalError::BareNeedsConfig),
    };
    let config = config::load(&config_path)?;

    let mut worktrees: Vec<Worktree> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    for (i, r) in records.iter().enumerate().filter(|(_, r)| !r.bare) {
        let (disk, path) = match std::fs::metadata(&r.path) {
            Ok(m) if m.is_dir() => (DiskState::Present, canonical_or(&r.path)),
            Ok(_) => (DiskState::Inaccessible(ErrKind::Other), r.path.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (DiskState::Missing, r.path.clone())
            }
            Err(e) => (
                DiskState::Inaccessible(ErrKind::from_io(&e)),
                r.path.clone(),
            ),
        };
        let mut id = display_id(&path, primary_path.as_deref());
        if !seen_ids.insert(id.clone()) {
            id = path.to_string_lossy().into_owned();
            seen_ids.insert(id.clone());
        }
        let excluded = config
            .exclude
            .iter()
            .find(|g| g.matches(&path))
            .map(|g| g.raw.clone());
        worktrees.push(Worktree {
            id: WorktreeId(id),
            path,
            primary: i == 0,
            head: r.head.clone(),
            branch: r.branch.clone(),
            detached: r.detached,
            locked: r.locked.clone(),
            prunable: r.prunable.clone(),
            disk,
            excluded,
        });
    }
    worktrees.sort_by(|a, b| b.primary.cmp(&a.primary).then_with(|| a.id.cmp(&b.id)));
    Ok(Inventory { worktrees, config })
}

fn canonical_or(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn proc_from(pid: u32, facts: ProcFacts, not_after: SystemTime) -> Proc {
    let status = match facts.start {
        Err(ProcError::NoSuchProcess) => ProcStatus::Exited,
        Err(ProcError::Denied) => ProcStatus::Denied,
        Err(_) => ProcStatus::Unknown,
        Ok(start) if start > not_after => ProcStatus::Reused,
        Ok(_) => ProcStatus::Alive,
    };
    let cwd = match (status, facts.cwd) {
        (ProcStatus::Alive, Ok(path)) => Some(PathObs::classify(&path)),
        _ => None,
    };
    let name = if status == ProcStatus::Alive || status == ProcStatus::Denied {
        facts.name
    } else {
        None
    };
    Proc {
        pid,
        name,
        status,
        cwd,
    }
}

fn collect_ports(
    probe: &dyn Probe,
    deadline: Instant,
    required: bool,
    done: mpsc::Sender<()>,
) -> (Vec<Listener>, CollectorStatus) {
    let started = SystemTime::now();
    let result = socket_table(probe, deadline);
    let _ = done.send(());
    let (parsed, source_note) = match result {
        Ok(r) => r,
        Err(note) => {
            return (
                Vec::new(),
                CollectorStatus::new(CoverageState::Unavailable, required).note(note),
            );
        }
    };
    let mut procs: BTreeMap<u32, Proc> = BTreeMap::new();
    for pid in parsed
        .listeners
        .iter()
        .filter_map(|l| l.pid)
        .collect::<BTreeSet<_>>()
    {
        procs.insert(pid, proc_from(pid, probe.process(pid), started));
    }
    let mut listeners: Vec<Listener> = parsed
        .listeners
        .into_iter()
        .map(|l| Listener {
            family: l.family,
            addr: l.addr,
            port: l.port,
            binder: l.pid.and_then(|p| procs.get(&p).cloned()),
            holders: Holders::NotChecked,
        })
        .collect();
    listeners.sort_by_key(|l| (l.port, l.addr, l.family));
    let mut status = CollectorStatus::new(CoverageState::Complete, required);
    if let Some(note) = source_note {
        status = status.note(note);
    }
    if !parsed.pid_column {
        status = CollectorStatus::new(CoverageState::Partial, required)
            .note("netstat output has no process column; ownership unavailable");
    } else if parsed.anomalies > 0 {
        status = CollectorStatus::new(CoverageState::Partial, required).note(format!(
            "{} listening sockets could not be parsed",
            parsed.anomalies
        ));
    }
    (listeners, status)
}

/// The listening-socket table from netstat, or from nettop when netstat
/// prints no table (macOS 27 hides the socket list from process trees that
/// include a non-platform binary) or rows it cannot parse (netstat truncates
/// long IPv6 addresses). The note records the fallback.
fn socket_table(
    probe: &dyn Probe,
    deadline: Instant,
) -> Result<(netstat::Parsed, Option<&'static str>), String> {
    let netstat = match probe.run(&Cmd::new(NETSTAT).args(["-anvW", "-p", "tcp"]), deadline) {
        Ok(o) if o.status == Some(0) => netstat::parse(&String::from_utf8_lossy(&o.stdout)),
        Ok(o) => return Err(format!("netstat exited with status {:?}", o.status)),
        Err(e) => return Err(format!("netstat: {e}")),
    };
    if netstat.header && netstat.pid_column && netstat.anomalies == 0 {
        return Ok((netstat, None));
    }
    let nettop = probe
        .run(
            &Cmd::new(NETTOP).args(["-L1", "-m", "tcp", "-n", "-J", "state"]),
            deadline,
        )
        .ok()
        .filter(|o| o.status == Some(0))
        .map(|o| nettop::parse(&String::from_utf8_lossy(&o.stdout)))
        .filter(|p| p.header);
    // A header alone proves nothing: nettop prints it even when it can see
    // no sockets. Never prefer a table that saw fewer listeners than netstat.
    let usable = |p: &netstat::Parsed| {
        p.flows > 0
            && p.listeners.len() + p.anomalies >= netstat.listeners.len() + netstat.anomalies
    };
    match nettop {
        Some(p) if usable(&p) && (p.anomalies == 0 || !netstat.header) => Ok((
            p,
            Some(if !netstat.header {
                "read with nettop (netstat table unavailable)"
            } else if !netstat.pid_column {
                "read with nettop (netstat shows no PIDs)"
            } else {
                "read with nettop (netstat table incomplete)"
            }),
        )),
        _ if netstat.header => Ok((netstat, None)),
        _ => Err("netstat printed no socket table and nettop saw no sockets".into()),
    }
}

fn collect_env(worktrees: &[Worktree], config: &Config) -> BTreeMap<WorktreeId, WorktreeEnv> {
    let wanted = env::Wanted {
        ports: config
            .ports
            .iter()
            .filter_map(|p| p.env.clone().map(|e| (p.name.clone(), e)))
            .collect(),
        database: config.database.clone(),
        compose_required: config.compose.is_some(),
    };
    worktrees
        .iter()
        .filter(|w| w.is_live() && w.excluded.is_none())
        .map(|w| {
            (
                w.id.clone(),
                env::collect(&w.path, &config.env_files, &wanted),
            )
        })
        .collect()
}

fn collect_docker(
    probe: &dyn Probe,
    forbidden: &[PathBuf],
    deadline: Instant,
    required: bool,
    netstat_done: mpsc::Receiver<()>,
) -> (Vec<Container>, CollectorStatus) {
    let fail = |state: CoverageState, note: &str| {
        (Vec::new(), CollectorStatus::new(state, required).note(note))
    };
    let Some(exe) = exec::resolve("docker", std::env::var_os("PATH").as_deref(), forbidden) else {
        let state = if required {
            CoverageState::Unavailable
        } else {
            CoverageState::NotApplicable
        };
        return fail(state, "docker CLI not found on a trusted PATH entry");
    };
    let cmd = Cmd::new(exe)
        .args([
            "context",
            "inspect",
            "--format",
            "{{json .Endpoints.docker.Host}}",
        ])
        .inherit(&["DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG"]);
    let socket = match probe.run(&cmd, deadline) {
        Ok(o) if o.status == Some(0) => match docker::parse_endpoint(&o.stdout) {
            Ok(s) => s,
            Err(docker::EndpointError::Remote) => {
                return fail(
                    CoverageState::Unavailable,
                    "the Docker context is not a local Unix socket",
                );
            }
            Err(_) => {
                return fail(
                    CoverageState::Unavailable,
                    "unexpected `docker context inspect` output",
                );
            }
        },
        Ok(_) => {
            return fail(
                CoverageState::Unavailable,
                "`docker context inspect` failed",
            );
        }
        Err(e) => {
            return fail(
                CoverageState::Unavailable,
                &format!("docker context inspect: {e}"),
            );
        }
    };
    let _ = netstat_done.recv_timeout(deadline.saturating_duration_since(Instant::now()));

    let get = |path: &str, cap: usize| probe.unix_get(&socket, path, deadline, cap);
    let ping = match get("/_ping", docker::HEADER_CAP + 64) {
        Ok(raw) => raw,
        Err(SocketError::Stopped) => {
            return (
                Vec::new(),
                CollectorStatus::new(CoverageState::Complete, required).note(
                    "engine stopped: no running containers (stopped containers were not inspected)",
                ),
            );
        }
        Err(SocketError::Denied) => {
            return fail(
                CoverageState::Unavailable,
                "permission denied on the Docker socket",
            );
        }
        Err(SocketError::Timeout) => {
            return fail(
                CoverageState::Unavailable,
                "timed out contacting the Docker engine",
            );
        }
        Err(_) => {
            return fail(
                CoverageState::Unavailable,
                "the Docker engine did not respond",
            );
        }
    };
    let Ok((headers, _)) = docker::parse_response(&ping) else {
        return fail(
            CoverageState::Unavailable,
            "malformed Docker engine response",
        );
    };
    let Some(version) = docker::negotiate(&headers) else {
        return fail(
            CoverageState::Unavailable,
            "Docker Engine API older than 1.41 or unknown",
        );
    };
    let raw = match get(
        &format!("/{version}/containers/json?all=1"),
        docker::HEADER_CAP + docker::BODY_CAP,
    ) {
        Ok(raw) => raw,
        Err(SocketError::TooLarge) => {
            return fail(
                CoverageState::Unavailable,
                "container list exceeds the size limit",
            );
        }
        Err(_) => return fail(CoverageState::Unavailable, "failed to list containers"),
    };
    let containers = docker::parse_response(&raw)
        .ok()
        .and_then(|(_, body)| docker::parse_containers(body, &PathObs::classify).ok());
    match containers {
        Some(c) => (c, CollectorStatus::new(CoverageState::Complete, required)),
        None => fail(CoverageState::Unavailable, "malformed container list"),
    }
}

type Confirmation = Result<Vec<(lsof::Holding, Proc)>, ErrKind>;

fn confirm(probe: &dyn Probe, ports: &[u16], deadline: Instant) -> Confirmation {
    let started = SystemTime::now();
    let list = ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let cmd = Cmd::new(LSOF)
        .args([
            "-nP",
            "-a",
            &format!("-iTCP:{list}"),
            "-sTCP:LISTEN",
            "-FpcPn",
        ])
        .stderr();
    let out = probe.run(&cmd, deadline).map_err(|e| e.kind())?;
    let holdings = match out.status {
        Some(0) => lsof::parse(&String::from_utf8_lossy(&out.stdout)),
        // Exit 1 with no output: no listening socket of the current user.
        Some(1) if out.stdout.is_empty() && out.stderr.is_empty() => Vec::new(),
        _ => return Err(ErrKind::Other),
    };
    let mut procs: BTreeMap<u32, Proc> = BTreeMap::new();
    for h in &holdings {
        procs
            .entry(h.pid)
            .or_insert_with(|| proc_from(h.pid, probe.process(h.pid), started));
    }
    Ok(holdings
        .into_iter()
        .map(|h| {
            let p = procs[&h.pid].clone();
            (h, p)
        })
        .collect())
}

fn apply_confirmation(listeners: &mut [Listener], ports: &[u16], result: Confirmation) {
    for l in listeners.iter_mut().filter(|l| ports.contains(&l.port)) {
        l.holders = match &result {
            Err(kind) => Holders::CheckFailed(*kind),
            Ok(holdings) => Holders::Confirmed(
                holdings
                    .iter()
                    .filter(|(h, _)| h.port == l.port && h.addr == l.addr)
                    .map(|(_, p)| p.clone())
                    .collect(),
            ),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::SystemProbe;

    /// Delegates to the real system but blocks forever (ignoring the
    /// deadline, like a hung syscall) when running netstat.
    struct HangingNetstat;

    impl Probe for HangingNetstat {
        fn run(&self, cmd: &Cmd, deadline: Instant) -> Result<crate::exec::Output, ExecError> {
            if cmd.program == Path::new(NETSTAT) {
                std::thread::sleep(Duration::from_secs(30));
            }
            SystemProbe.run(cmd, deadline)
        }
        fn process(&self, pid: u32) -> ProcFacts {
            SystemProbe.process(pid)
        }
        fn unix_get(
            &self,
            s: &Path,
            p: &str,
            d: Instant,
            c: usize,
        ) -> Result<Vec<u8>, SocketError> {
            SystemProbe.unix_get(s, p, d, c)
        }
    }

    /// Delegates to the real system, but netstat prints nothing (macOS 27
    /// behaviour for process trees with a non-platform binary).
    struct EmptyNetstat;

    impl Probe for EmptyNetstat {
        fn run(&self, cmd: &Cmd, deadline: Instant) -> Result<crate::exec::Output, ExecError> {
            if cmd.program == Path::new(NETSTAT) {
                return Ok(crate::exec::Output {
                    status: Some(0),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                });
            }
            SystemProbe.run(cmd, deadline)
        }
        fn process(&self, pid: u32) -> ProcFacts {
            SystemProbe.process(pid)
        }
        fn unix_get(
            &self,
            s: &Path,
            p: &str,
            d: Instant,
            c: usize,
        ) -> Result<Vec<u8>, SocketError> {
            SystemProbe.unix_get(s, p, d, c)
        }
    }

    /// Scripted netstat and nettop output.
    struct Scripted(&'static str, &'static str);

    impl Probe for Scripted {
        fn run(&self, cmd: &Cmd, _: Instant) -> Result<crate::exec::Output, ExecError> {
            let text = if cmd.program == Path::new(NETSTAT) {
                self.0
            } else {
                self.1
            };
            Ok(crate::exec::Output {
                status: Some(0),
                stdout: text.as_bytes().to_vec(),
                stderr: Vec::new(),
            })
        }
        fn process(&self, pid: u32) -> ProcFacts {
            SystemProbe.process(pid)
        }
        fn unix_get(
            &self,
            _: &Path,
            _: &str,
            _: Instant,
            _: usize,
        ) -> Result<Vec<u8>, SocketError> {
            Err(SocketError::Other)
        }
    }

    #[test]
    fn socket_table_never_trusts_a_blind_or_smaller_fallback() {
        let soon = Instant::now() + Duration::from_secs(1);
        let header = "Proto Recv-Q Send-Q  Local Address  Foreign Address  (state)\n";
        // Both blind: nettop prints only its header.
        assert!(socket_table(&Scripted("", ",state,\n"), soon).is_err());
        // netstat blind, nettop sees sockets.
        let (p, note) = socket_table(
            &Scripted("", ",state,\nnc.7,,\ntcp4 127.0.0.1:3000<->*:*,Listen,\n"),
            soon,
        )
        .unwrap();
        assert_eq!((p.listeners.len(), p.listeners[0].pid), (1, Some(7)));
        assert!(note.is_some());
        // netstat has an unparseable row; nettop sees fewer listeners, so
        // netstat's partial table stands.
        let netstat = format!(
            "{header}tcp4 0 0 127.0.0.1.3000 *.* LISTEN\ntcp6 0 0 fe80::5c16:88ff:.51085 *.* LISTEN\n"
        );
        let netstat: &'static str = Box::leak(netstat.into_boxed_str());
        let (p, note) = socket_table(
            &Scripted(
                netstat,
                ",state,\nx.1,,\ntcp4 127.0.0.1:9<->1.2.3.4:5,Established,\n",
            ),
            soon,
        )
        .unwrap();
        assert_eq!((p.listeners.len(), p.anomalies, note), (1, 1, None));
    }

    #[test]
    fn empty_netstat_falls_back_to_nettop() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done, _rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(5);
        let (listeners, status) = collect_ports(&EmptyNetstat, deadline, true, done);
        assert_eq!(status.state, CoverageState::Complete, "{:?}", status.notes);
        assert!(status.notes.iter().any(|n| n.contains("nettop")));
        let own = listeners
            .iter()
            .find(|l| l.port == port)
            .expect("own listener");
        assert_eq!(own.binder.as_ref().map(|p| p.pid), Some(std::process::id()));
    }

    fn repo(config: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .current_dir(dir.path())
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join(".forvi.toml"), config).unwrap();
        std::fs::write(dir.path().join(".env"), "PORT=3999\n").unwrap();
        dir
    }

    #[test]
    fn blocked_collector_is_abandoned_at_the_deadline() {
        let dir = repo("version = 1\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n");
        let opts = ScanOptions {
            repo: Some(dir.path().to_path_buf()),
            deadline: Duration::from_millis(800),
            ..Default::default()
        };
        let start = Instant::now();
        let report = scan(&opts, Arc::new(HangingNetstat)).unwrap();
        assert!(
            start.elapsed() < Duration::from_millis(1500),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(report.coverage.ports.state, CoverageState::Unavailable);
        assert_eq!(report.status, crate::report::Status::Incomplete);
        assert!(bounded::abandoned() >= 1);
    }

    #[test]
    fn optional_ports_failure_does_not_make_the_scan_incomplete() {
        let dir = repo("version = 1\n");
        let opts = ScanOptions {
            repo: Some(dir.path().to_path_buf()),
            deadline: Duration::from_millis(800),
            ..Default::default()
        };
        let report = scan(&opts, Arc::new(HangingNetstat)).unwrap();
        assert!(!report.coverage.ports.required);
        assert_eq!(report.status, crate::report::Status::Pass);
    }

    #[test]
    fn reused_pid_is_detected_by_start_time() {
        let earlier = SystemTime::now() - Duration::from_secs(60);
        let facts = SystemProbe.process(std::process::id());
        let p = proc_from(std::process::id(), facts, earlier);
        assert_eq!(p.status, ProcStatus::Reused);
        assert_eq!(
            p.cwd, None,
            "a reused PID's cwd is never read into the model"
        );
    }
}
